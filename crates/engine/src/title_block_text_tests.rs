//! A title block's text on a sheet (#4890 B3): the built-in block on a new drawing, its values
//! typed over its cells so each test knows its text. Places come from the cell text rule
//! (`geom::cell`), widths from `paper_lines`, which measures what the runs are set from.

use std::collections::{BTreeMap, BTreeSet};

use cad_values::Vec2;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::cell::{MAX_TEXT_BYTES, PaperText};
use solidcraft_geom::paper::text::{TextRun, font_in};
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

/// Steel for every body of the design, set in the model with the drawing closed and opened again: without a
/// material there is no mass to print.
fn made_of_steel(s: &mut Session) {
    let drawing = solidcraft_doc::ids::encode(s.drawing("test").unwrap().id);
    let bodies: Vec<String> = s.model.state().bodies.iter().map(|body| body.name.clone()).collect();
    run(s, "drawing.close", json!({}));
    run(s, "material.assign", json!({"bodies": bodies, "material": "Steel"}));
    run(s, "drawing.open", json!({"drawing": drawing}));
}

/// Whether `run` is what a drawing saved before #22084 prints for a part with no material: "Default" and a mass.
/// Neither prints once its language is set.
fn of_no_material(run: &TextRun) -> bool {
    run.text == "Default" || run.text.ends_with(" kg")
}

/// [`drawing`] with the ISO 7200 block, whose cells are larger and more.
fn iso_7200_drawing() -> (Session, u64) {
    let (mut s, sheet) = drawing();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": "iso-7200"}));
    (s, sheet)
}

/// The design SolidCraft 0.69.0 saved with a drawing of it (`asme-zone-strip-0.69.0.sc`: one box, nobody
/// having named the design, and one sheet with the built-in title block), its file changed by `edit` to
/// what that release would have saved for another choice, opened with its drawing: the session, the sheet's
/// id and the drawing as the file has it.
fn saved_by_0_69_0(edit: impl FnOnce(&mut Value)) -> (Session, u64, Value) {
    let mut design: Value = serde_json::from_str(include_str!("tests/fixtures/asme-zone-strip-0.69.0.sc")).unwrap();
    edit(&mut design);
    // A folder for each call: tests side by side each open their own.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let folder = crate::tests::Folder::new(&format!("saved-by-0-69-0-{call}"));
    // A design nobody named takes its file's name as it opens, so that is the name nobody gave it.
    let path = folder.path("Untitled.sc");
    std::fs::write(&path, design.to_string()).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "drawing.open", json!({"drawing": "Saved ASME"}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    (s, sheet, design["drawings"][0].clone())
}

/// A drawing 0.69.0 saved prints and counts as it did there (#22084): under a comma profile its scale and
/// mass keep their point, in a French drawing the design nobody named is still Untitled, and its title
/// block is the ISO 7200 one to the sheet panel, with no date format beside its date. Its language or its
/// profile set again, to the same one too, it follows them as a new drawing does, and undo puts it back.
#[test]
fn a_drawing_saved_by_0_69_0_prints_as_it_did_until_its_language_or_profile_is_set() {
    use crate::paper_words::{BuiltInBlock, built_in_block};
    crate::paper_words::install_test_catalogs();
    // ISO 129-1's built-in profile as 0.69.0 saves it.
    let comma = json!({
        "id": "iso_129_1", "version": 1, "name": "ISO 129-1", "edition": "ISO 129-1:2018",
        "number": {"marker": "comma", "groups": false, "leading_zero": true, "trailing_zeros": true, "ties": "half_even"},
        "length_decimals": 2, "angle_decimals": 2, "tolerance_decimals": 2, "repeat": "times"
    });
    let (mut s, sheet, _) = saved_by_0_69_0(|design| {
        let drawing = &mut design["drawings"][0];
        drawing["language"] = json!("fr");
        drawing["drafting_profile"] = comma;
        drawing["sheets"][0]["scale"] = json!("1:2.5");
    });
    let shown = |s: &mut Session| {
        let cells = cells(s);
        ["title", "scale", "mass", "document_type"]
            .map(|name| cells.iter().find(|cell| cell["name"] == name).unwrap()["text"].as_str().unwrap_or_default().to_string())
    };
    made_of_steel(&mut s);
    let old = shown(&mut s);
    assert_eq!((old[0].as_str(), old[1].as_str(), old[3].as_str()), ("Untitled", "1:2.5", "Part drawing"));
    assert!(old[2].contains('.') && !old[2].contains(','), "{old:?}");
    let drawn = runs(&s, sheet);
    find(&drawn, "Title");
    assert!(drawn.iter().all(|run| !["YYYY-MM-DD", "Titre", "Sans titre"].contains(&run.text.as_str())));
    let block = s.drawing("test").unwrap().sheets[0].title_block.clone().unwrap();
    assert_eq!(built_in_block(&block), Some(BuiltInBlock::Iso7200));
    for set in [json!({"language": "fr"}), json!({"profile": "iso_129_1"})] {
        run(&mut s, "drawing.set", set.clone());
        let now = shown(&mut s);
        assert_eq!((now[0].as_str(), now[1].as_str(), now[2].as_str()), ("Sans titre", "1:2,5", old[2].replace('.', ",").as_str()), "{set}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(shown(&mut s), old, "{set}, undone");
    }
}

/// Which built-in title block a sheet has: the standard, the ISO 7200 and the compact one as they are now,
/// in any language, and the last two as 0.69.0 saved them, its file's own block and that block without its top row; one with
/// a label or a rectangle of someone's own is neither.
#[test]
fn a_built_in_block_is_known_as_any_release_saved_it() {
    use crate::paper_words::{BuiltInBlock, built_in_block};
    use solidcraft_geom::title_block::{TitleBlock, compact_block, default_block, iso_7200_block};
    let (.., saved) = saved_by_0_69_0(|_| {});
    let saved = saved["sheets"][0]["title_block"].clone();
    let read = |block: &Value| serde_json::from_value::<TitleBlock>(block.clone()).unwrap();
    let mut compact = saved.clone();
    compact["size_mm"] = json!([180.0, 49.0]);
    compact["cells"].as_array_mut().unwrap().retain(|cell| cell["rect_mm"][1].as_f64().unwrap() < 49.0);
    for (block, name) in [
        (read(&saved), BuiltInBlock::Iso7200),
        (read(&compact), BuiltInBlock::Compact),
        (default_block(), BuiltInBlock::Standard),
        (iso_7200_block(), BuiltInBlock::Iso7200),
        (compact_block(), BuiltInBlock::Compact),
    ] {
        assert_eq!(built_in_block(&block), Some(name));
        let mut own = block.clone();
        own.cells[0].label.as_mut().unwrap().text = PaperText::typed("Benennung");
        assert_eq!(built_in_block(&own), None);
        let mut own = block;
        own.cells[2].rect_mm[2] -= 1.0;
        assert_eq!(built_in_block(&own), None);
    }
}

/// A built-in template's note writes its tolerances with the drawing's decimal mark, as the dimensions
/// under it (#22084); the same words typed over the cell stay as typed.
#[test]
fn a_templates_note_writes_its_tolerances_with_the_drawings_mark() {
    let (mut s, _) = drawing();
    let note = |s: &mut Session| cells(s).into_iter().find(|cell| cell["name"] == "general_tolerances").unwrap()["text"].clone();
    let point = "Unless stated: linear ±0.2 mm, angles ±0.5°. Break sharp edges 0.2 mm.";
    assert_eq!(note(&mut s), point);
    run(&mut s, "drawing.set", json!({"profile": "iso_129_1"}));
    assert_eq!(note(&mut s), "Unless stated: linear ±0,2 mm, angles ±0,5°. Break sharp edges 0,2 mm.");
    typed(&mut s, json!({"general_tolerances": point}));
    assert_eq!(note(&mut s), point);
}

/// #36553: the general tolerance of the part goes before the tolerances of a built-in template's note, each of
/// its lines on a line of its own and with the drawing's words and decimal mark. What the note says beside its
/// tolerances stays on a line under it. A part without one keeps the note.
#[test]
fn a_parts_general_tolerance_goes_before_the_templates_tolerances() {
    let (mut s, sheet) = drawing();
    let (template, printed) = (tolerances(&mut s)["text"].clone(), runs(&s, sheet));
    let table = json!({"ranges": [{"up_to": 30, "deviation": 0.2}, {"deviation": 0.3}], "angle_deg": 1});
    let given = json!({"sizes": table, "applies_to": ["sizes", "distances", "angles"], "text": "company standard 47.11"});
    run(&mut s, "annotation.general.set", given.clone());
    let lines = ["company standard 47.11", "Sizes, Distances: ≤ 30 ±0.2; > 30 ±0.3 mm; Angles: ±1°", "Break sharp edges 0.2 mm."];
    assert_eq!(tolerances(&mut s)["text"], lines.join("\n"));
    assert_eq!(tolerances(&mut s)["under_general"], lines[2]);
    let on_paper = runs(&s, sheet);
    let at: Vec<f64> = lines.iter().map(|line| find(&on_paper, line).origin.y).collect();
    assert!(at.windows(2).all(|pair| pair[0] > pair[1]), "one under the other: {at:?}");
    let said = notes(&mut s, "general_tolerances");
    assert!(!said.as_array().into_iter().flatten().any(|note| note["fit"] == "too_long" || note["fit"] == "clipped"), "{said}");
    run(&mut s, "annotation.general.clear", json!({}));
    assert_eq!((tolerances(&mut s)["text"].clone(), runs(&s, sheet)), (template, printed), "as before it had one");
    run(&mut s, "annotation.general.set", given);
    run(&mut s, "drawing.set", json!({"profile": "iso_129_1"}));
    assert_eq!(tolerances(&mut s)["text"], lines.join("\n").replace("0.", "0,"), "the decimals, and not the text");
    // In inches too: the sentence has its own unit.
    let inches = json!({"ranges": [{"up_to": 1, "deviation": 0.005}, {"deviation": 0.01}], "unit": "in"});
    run(&mut s, "annotation.general.set", json!({"sizes": inches, "text": null}));
    run(&mut s, "drawing.set", json!({"units": "in", "profile": "asme_y14_5"}));
    assert_eq!(tolerances(&mut s)["text"], "Sizes, Distances: ≤ 1 ±0.005; > 1 ±0.01 in\nBreak sharp edges 0.2 mm.");
}

/// The general tolerance prints every place it was given with, so a small one is never ±0. Its surface profile is in
/// millimetres, and a drawing in another unit says so.
#[test]
fn a_general_tolerance_prints_its_own_places_and_its_profiles_unit() {
    let (mut s, _) = drawing();
    let table = json!({"ranges": [{"up_to": 0.12345678, "deviation": 0.0000004}], "angle_deg": 0.0000005, "unit": "in"});
    run(&mut s, "annotation.general.set", json!({"sizes": table, "surface": {"tolerance_mm": 0.0000003}}));
    let sizes = "Sizes: ≤ 0.12345678 ±0.0000004 in; Angles: ±0.0000005°";
    assert_eq!(tolerances(&mut s)["text"], format!("{sizes}\nSurface profile: 0.0000003\nBreak sharp edges 0.2 mm."));
    run(&mut s, "drawing.set", json!({"units": "in"}));
    assert_eq!(tolerances(&mut s)["text"], format!("{sizes}\nSurface profile: 0.0000003 mm\nBreak sharp edges 0.2 mm."));
    // What the design is in says how a reply writes it.
    let said = run(&mut s, "annotation.general.inspect", json!({}));
    assert!(said["text"].as_str().unwrap().ends_with("Surface profile: 0.0000003"), "{said}");
}

/// A built-in note a release before the notes were messages saved, typed in English, is the built-in note, and an
/// assembly's keeps where its parts' tolerances are. In the drawing's language.
#[test]
fn a_built_in_note_keeps_what_it_says_beside_its_tolerances_however_it_was_saved() {
    use solidcraft_doc::drawing::template::{ASSEMBLY_NOTE, PART_NOTE};
    crate::paper_words::install_test_catalogs();
    let (mut s, _) = drawing();
    run(&mut s, "annotation.general.set", json!({"text": "company standard 4711"}));
    let part = "Unless stated: linear ±0.2 mm, angles ±0.5°. Break sharp edges 0.2 mm.";
    let before = "Unless stated: assembled positions ±0.5 mm, angles ±1°. Part tolerances are on the part drawings.";
    let now = "Unless stated: positions ±0.5 mm, angles ±1°. Part tolerances: part drawings.";
    let message = |id: &str| json!({"message": id});
    for (note, under) in [
        (message(PART_NOTE), "Break sharp edges 0.2 mm."),
        (json!(part), "Break sharp edges 0.2 mm."),
        (message(ASSEMBLY_NOTE), "Part tolerances: part drawings."),
        (json!(now), "Part tolerances: part drawings."),
        (json!(before), "Part tolerances: part drawings."),
    ] {
        typed(&mut s, json!({"general_tolerances": note}));
        assert_eq!(tolerances(&mut s)["text"], format!("company standard 4711\n{under}"), "{note}");
    }
    typed(&mut s, json!({"general_tolerances": part}));
    run(&mut s, "drawing.set", json!({"language": "de"}));
    assert_eq!(tolerances(&mut s)["text"], "company standard 4711\nKanten 0.2 mm brechen.");
}

/// What someone wrote over the cell, in a template or on the sheet, or in a block of their own stays whole, with
/// the part's general tolerance over it.
#[test]
fn a_note_of_someones_own_stays_whole_under_the_parts_general_tolerance() {
    let (mut s, _) = drawing();
    let note = "By hand: ±0.4 mm\nBreak sharp edges 0.2 mm.";
    typed(&mut s, json!({"general_tolerances": note}));
    run(&mut s, "drawing.set", json!({"profile": "iso_129_1"}));
    run(&mut s, "annotation.general.set", json!({"text": "ISO 2768-mK"}));
    let cell = tolerances(&mut s);
    assert_eq!((&cell["text"], &cell["under_general"]), (&json!(format!("ISO 2768-mK\n{note}")), &json!(note)));
    run(&mut s, "annotation.general.clear", json!({}));
    let cell = tolerances(&mut s);
    assert_eq!((&cell["text"], cell.get("under_general")), (&json!(note), None));
    // The same for the words in a block of someone's own.
    run(&mut s, "annotation.general.set", json!({"text": "ISO 2768-mK"}));
    let mut block = serde_json::to_value(&s.drawing("test").unwrap().sheets[0].title_block).unwrap();
    let own = block["cells"].as_array_mut().unwrap().iter_mut().find(|cell| cell["name"] == "general_tolerances").unwrap();
    own["kind"]["text"]["content"] = json!([{"text": "Welds: see plan"}]);
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block, "title_block_overrides": null}));
    assert_eq!(tolerances(&mut s)["text"], "ISO 2768-mK\nWelds: see plan");
}

/// All a general tolerance can say, with the template's sentence under it, is whole and inside its cell on A4 and
/// A3, in English and German, in mm and inches, and in a drawing 0.69.0 saved, which doesn't shrink its texts.
#[test]
fn a_full_general_tolerance_stays_inside_its_cell() {
    crate::paper_words::install_test_catalogs();
    let ranges = |k: f64| json!([{"up_to": 6.0 * k, "deviation": 0.1 * k}, {"up_to": 30.0 * k, "deviation": 0.2 * k}, {"deviation": 0.3 * k}]);
    let with_all = |s: &mut Session, face: [[f64; 3]; 3], unit: &str| {
        let plane = run(s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].clone();
        for at in face {
            run(s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": at}, "at": [0, -10]}));
        }
        let sizes = json!({"ranges": ranges(if unit == "in" { 0.04 } else { 1.0 }), "unit": unit, "angle_deg": 0.5});
        let surface = json!({"tolerance_mm": 0.3, "datums": [{"letters": "A"}, {"letters": "B"}, {"letters": "C"}]});
        let all = json!({"standard": "iso2768_1_1989", "text": "company standard 4711", "sizes": sizes, "surface": surface, "applies_to": ["sizes", "distances", "angles"]});
        run(s, "annotation.general.set", all);
    };
    let inside = |s: &mut Session, sheet: u64, called: &str, edges: &str| -> f64 {
        let cell = placed(s, "general_tolerances");
        let set = value_caps(s, sheet, "general_tolerances");
        let said = tolerances(s)["text"].as_str().unwrap().to_owned();
        let words = |text: &str| text.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        let on_paper = set.iter().map(|(r, _)| r.text.as_str()).collect::<Vec<_>>().join(" ");
        assert_eq!(words(&on_paper), words(&said), "{called}: whole");
        assert!(said.lines().last() == Some(edges) && said.lines().count() == 4, "{called}: {said}");
        assert!(set.iter().any(|(r, _)| r.text == edges), "{called}: on a row of its own: {on_paper}");
        for (r, cap) in &set {
            let end = r.glyphs.last().map_or(r.origin.x, |g| r.origin.x + g.x + g.advance);
            let (left, right) = (cell.value_box.min.x - 1e-6, cell.value_box.max.x + 1e-6);
            assert!(r.origin.x >= left && end <= right, "{called}: `{}` beside its cell", r.text);
            assert!(r.origin.y >= cell.value_box.min.y - 1e-6 && r.origin.y + cap <= cell.value_box.max.y + 1e-6, "{called}: `{}`", r.text);
        }
        set.iter().map(|(_, cap)| *cap).fold(f64::INFINITY, f64::min)
    };
    let mut caps = Vec::new();
    for unit in ["mm", "in"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
        with_all(&mut s, [[50.0, 25.0, 0.0], [0.0, 25.0, 10.0], [50.0, 50.0, 10.0]], unit);
        for template in ["iso-a4-part", "iso-a3-part"] {
            run(&mut s, "drawing.create", json!({"template": template}));
            let sheet = s.drawing("test").unwrap().sheets[0].id;
            for (language, edges) in [("en", "Break sharp edges 0.2 mm."), ("de", "Kanten 0.2 mm brechen.")] {
                run(&mut s, "drawing.set", json!({"language": language}));
                let called = format!("{template} {language} {unit}");
                let cap = inside(&mut s, sheet, &called, edges);
                let too_long = notes(&mut s, "general_tolerances").to_string().contains("too_long");
                assert_eq!(too_long, cap < 1.8 - 1e-6, "{called}: {cap} mm");
                caps.push((called, cap));
            }
            run(&mut s, "drawing.close", json!({}));
        }
    }
    assert!(caps.iter().all(|(_, cap)| *cap > 1.2), "{caps:?}");
}

/// A drawing that prints as 0.69.0 saved it, its built-in note typed: the general tolerance its part gets now goes
/// into the cell whole, smaller than the release would have set it, and the sentence on the edges stays.
#[test]
fn a_drawing_saved_by_0_69_0_takes_its_parts_general_tolerance_inside_its_cell() {
    let (mut s, sheet, saved) = saved_by_0_69_0(|_| {});
    let note = saved["sheets"][0]["title_block_overrides"]["general_tolerances"].clone();
    assert_eq!(note, "Unless stated: linear ±0.2 mm, angles ±0.5°. Break sharp edges 0.2 mm.");
    let printed = runs(&s, sheet);
    let component = saved["sheets"][0]["documents"]["component"].clone();
    let sizes =
        json!({"ranges": [{"up_to": 6, "deviation": 0.1}, {"up_to": 30, "deviation": 0.2}, {"deviation": 0.3}], "angle_deg": 0.5, "unit": "mm"});
    run(&mut s, "annotation.general.set", json!({"component": component, "sizes": sizes, "text": "company standard 4711, and a longer name for it"}));
    assert!(s.drawing("test").unwrap().prints_as_saved);
    let said = tolerances(&mut s);
    assert_eq!(said["under_general"], "Break sharp edges 0.2 mm.");
    let value_box = placed(&s, "general_tolerances").value_box;
    let set = value_caps(&s, sheet, "general_tolerances");
    assert!(set.iter().any(|(r, _)| r.text == "Break sharp edges 0.2 mm."), "{said}");
    for (r, _) in &set {
        let end = r.glyphs.last().map_or(r.origin.x, |g| r.origin.x + g.x + g.advance);
        assert!(end <= value_box.max.x + 1e-6 && r.origin.y >= value_box.min.y - 1e-6, "`{}` in its cell", r.text);
    }
    run(&mut s, "annotation.general.clear", json!({"component": component}));
    assert_eq!(runs(&s, sheet), printed, "as 0.69.0 printed it");
}

/// The sheet's cell for general tolerances, as `drawing.inspect` gives it.
fn tolerances(s: &mut Session) -> Value {
    cells(s).into_iter().find(|cell| cell["name"] == "general_tolerances").unwrap()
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
    near(find(&drawn, "Bracket").origin, Vec2::new(b.min.x, b.center().y - 1.75));
    let sheet_cell = placed(&s, "sheet");
    let one_of_one = find(&drawn, "1/1");
    near(
        one_of_one.origin + Vec2::new(width("1/1", 2.5) / 2.0, 0.0),
        Vec2::new(sheet_cell.value_box.center().x, sheet_cell.value_box.center().y - 1.25),
    );
    assert!(drawn.iter().all(|r| r.font == drawn[0].font && r.angle == 0.0 && !r.rtl));
    // Each label, and each value's lines in its box, which read as its text: the general tolerances'
    // note breaks between words. The projection symbol's cell has a label and no text, and a field
    // with no value shows nothing. The date's cell has its format too, under its empty value.
    let mut values = 0;
    for cell in cells(&mut s).into_iter().filter(|c| c["text"] != "") {
        let value_box = placed(&s, cell["name"].as_str().unwrap()).value_box;
        let lines: Vec<&str> = drawn.iter().filter(|r| value_box.contains(r.origin)).map(|r| r.text.as_str()).collect();
        assert_eq!(lines.join(" "), cell["text"], "{}", cell["name"]);
        values += lines.len();
    }
    assert_eq!(drawn.iter().filter(|r| r.text == "YYYY-MM-DD").count(), 1);
    assert_eq!(drawn.len(), 16 + 1 + values, "{:?}", drawn.iter().map(|r| &r.text).collect::<Vec<_>>());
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
    let (mut s, sheet) = iso_7200_drawing();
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

/// SolidCraft's own materials and finishes print in the drawing's language wherever a sheet shows them
/// (#22084): in the title block, in a parts list and in a note, whichever language the finish was picked
/// in, while the design keeps what it has. A material the design defines and a finish someone typed
/// print as they are, and no design can define a material by one of SolidCraft's names.
#[test]
fn library_materials_and_common_finishes_print_in_the_drawings_language_all_over_the_sheet() {
    crate::paper_words::install_test_catalogs();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    assert!(s.execute("material.create", &json!({"name": "Steel", "density_g_cm3": 1})).is_err(), "one of SolidCraft's names");
    run(&mut s, "material.create", json!({"name": "Steel 4140", "density_g_cm3": 7.85}));
    let shown = |s: &mut Session, language: &str| {
        run(s, "drawing.set", json!({"language": language}));
        let d = s.drawing("test").unwrap().clone();
        let scene = build(s, &d, d.sheets[0].id).unwrap().scene;
        let words = |kind: ObjectKind| {
            let items = scene.groups.iter().filter(move |g| g.kind == kind).flat_map(|g| &g.items);
            items.filter_map(|item| if let Item::Text(run) = item { Some(run.text.clone()) } else { None }).collect::<Vec<_>>()
        };
        [words(ObjectKind::TitleBlock), words(ObjectKind::PartsList), words(ObjectKind::Note)]
    };
    for (material, finish, in_french, in_german) in [
        ("Steel", "Eloxiert, schwarz", ["Acier", "Anodisation, noire"], ["Stahl", "Eloxiert, schwarz"]),
        ("Steel 4140", "Anodised 15 µm, black", ["Steel 4140", "Anodised 15 µm, black"], ["Steel 4140", "Anodised 15 µm, black"]),
    ] {
        run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": material}));
        run(&mut s, "document.metadata.set", json!({"values": {"finish": finish}}));
        run(&mut s, "drawing.create", json!({"name": material}));
        let sheet = solidcraft_doc::ids::encode(s.drawing("test").unwrap().sheets[0].id);
        let list = run(&mut s, "drawing.table.add", json!({"sheet": sheet, "kind": "parts_list"}))["table"].clone();
        let id = solidcraft_doc::ids::decode(list.as_str().unwrap()).unwrap();
        let columns = s.drawing("test").unwrap().tables.by_id(id).unwrap().table.columns.clone();
        let mut columns = serde_json::to_value(&columns).unwrap();
        let mut added = columns.as_array().unwrap().iter().find(|c| c["name"] == "material").unwrap().clone();
        added["name"] = json!("finish");
        added["content"] = serde_json::from_str(&added["content"].to_string().replace("material", "finish")).unwrap();
        columns.as_array_mut().unwrap().push(added);
        run(&mut s, "drawing.table.edit", json!({"table": list, "set": {"columns": columns}}));
        for (key, y) in [("material", 200.0), ("finish", 220.0)] {
            let content = json!([{"field": {"source": "component", "key": key}}]);
            run(&mut s, "drawing.note.add", json!({"anchor": {"sheet": sheet}, "at": [60.0, y], "content": content}));
        }
        for (language, words) in [("fr", in_french), ("de", in_german)] {
            for (place, printed) in ["title block", "parts list", "notes"].iter().zip(shown(&mut s, language)) {
                for word in words {
                    assert!(printed.iter().any(|text| text == word), "{word} in the {place} in {language}: {printed:?}");
                }
            }
        }
        assert_eq!((s.doc.body_material("Block").as_str(), s.doc.metadata.finish()), (material, Some(finish)), "the design keeps its own");
        run(&mut s, "drawing.close", json!({}));
    }
}

/// A drawing saved by 0.69.0 prints its material and finish as that release did, letter for letter, until
/// its language is set (#22084).
#[test]
fn a_drawing_saved_by_0_69_0_keeps_its_material_and_finish_until_its_language_is_set() {
    crate::paper_words::install_test_catalogs();
    let (mut s, ..) = saved_by_0_69_0(|design| {
        design["metadata"] = json!({"material": "Steel", "finish": "Eloxiert, schwarz"});
        design["drawings"][0]["language"] = json!("fr");
    });
    let shown = |s: &mut Session| {
        let cells = cells(s);
        ["material", "finish"].map(|name| cells.iter().find(|cell| cell["name"] == name).unwrap()["text"].as_str().unwrap().to_string())
    };
    // The file's sheet may document nothing: the design, then.
    let source = solidcraft_doc::ids::encode(s.drawing("test").unwrap().sources[0].id);
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "documents": {"source": source, "component": 0}}));
    assert_eq!(shown(&mut s), ["Steel", "Eloxiert, schwarz"]);
    run(&mut s, "drawing.set", json!({"language": "fr"}));
    assert_eq!(shown(&mut s), ["Acier", "Anodisation, noire"]);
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
/// from under the label, as far from it as the values of the row below are from theirs: a part's tolerances note on a
/// new drawing. A line break always breaks. What
/// doesn't fit is noted by `drawing.inspect`, and shown whole: too many characters; too many lines, or a word
/// or line too wide, in letters smaller than the smallest a sheet should have.
#[test]
fn a_wrapped_value_breaks_to_its_box_and_what_doesnt_fit_is_noted() {
    let (mut s, sheet) = drawing();
    let tolerances = placed(&s, "general_tolerances").value_box;
    let note = cells(&mut s).into_iter().find(|c| c["name"] == "general_tolerances").unwrap()["text"].as_str().unwrap().to_string();
    let wrapped = paper_lines(&note, None, "", 2.5, Some(tolerances.size().x), &TextStyle::default()).unwrap();
    assert!(wrapped.lines.len() > 1, "{wrapped:?}");
    let drawn = runs(&s, sheet);
    for (row, (line, w)) in wrapped.lines.iter().enumerate() {
        near(find(&drawn, line).origin, Vec2::new(tolerances.min.x, tolerances.max.y - UNDER_A_SMALL_LABEL_MM - 2.5 - row as f64 * wrapped.pitch));
        assert!(*w <= tolerances.size().x);
    }
    assert_eq!(notes(&mut s, "general_tolerances"), Value::Null);
    typed(
        &mut s,
        json!({
            "legal_owner": "One\nTwo\nThree\nFour",
            "title": "i".repeat(26),
            "reference": "W".repeat(40),
            "general_tolerances": "Supercalifragilistic".repeat(4),
        }),
    );
    let too_long = json!([{"fit": "width"}, {"fit": "too_long"}]);
    assert_eq!(notes(&mut s, "legal_owner"), too_long);
    assert_eq!(notes(&mut s, "title"), Value::Null, "no most letters: a description is as long as it has to be");
    assert_eq!(notes(&mut s, "reference"), too_long);
    assert_eq!(notes(&mut s, "general_tolerances"), too_long);
    let drawn = runs(&s, sheet);
    for text in ["One", "Two", "Three", "Four", &"i".repeat(26), &"W".repeat(40), &"Supercalifragilistic".repeat(4)] {
        find(&drawn, text);
    }
}

/// A text of any length is there whole in its cell (#22084), in the largest letters that fit it, on one row or
/// more: never cut, never over the line below. From where not even 1.8 mm letters fit, its notes say that it is
/// too long, and Check Drawing names its cell. In each block; the title's row is a low one, the notes' a tall one.
#[test]
fn a_text_of_any_length_is_whole_in_its_cell_and_too_long_is_said() {
    for block in ["built-in", "iso-7200", "compact"] {
        let (mut s, sheet) = drawing();
        run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block}));
        let words = "Unless stated: linear ±0.2 mm, angles ±0.5°. Break sharp edges 0.2 mm. ";
        for name in ["general_tolerances", "legal_owner", "title", "finish"] {
            let (mut smaller, mut too_long, mut last) = (0, 0, f64::INFINITY);
            for count in [2, 4, 6, 8, 10, 12, 16, 20, 28, 40, 60, 90] {
                let note: String = words.repeat(8).split_whitespace().take(count).collect::<Vec<_>>().join(" ");
                typed(&mut s, json!({name: note}));
                let value_box = placed(&s, name).value_box;
                let set = value_caps(&s, sheet, name);
                let text = set.iter().map(|(r, _)| r.text.as_str()).collect::<Vec<_>>().join(" ");
                assert_eq!(text, note, "{block} {name}: whole");
                let cap = set.iter().map(|(_, cap)| *cap).fold(f64::INFINITY, f64::min);
                assert!(cap <= last + 0.02, "{block} {name}: more words are never in larger letters: {cap} after {last}");
                last = cap;
                for (r, _) in &set {
                    let end = r.glyphs.last().map_or(r.origin.x, |g| r.origin.x + g.x + g.advance);
                    assert!(end <= value_box.max.x + 1e-6 && r.origin.y >= value_box.min.y - 1e-6, "{block} {name}: `{}` in its cell", r.text);
                }
                let said = notes(&mut s, name).to_string();
                assert_eq!(said.contains("too_long"), cap < 1.8 - 1e-6, "{block} {name}, {count} words at {cap} mm: {said}");
                smaller += usize::from(said.contains("width"));
                too_long += usize::from(said.contains("too_long"));
                let check = run(&mut s, "drawing.check", json!({}));
                let named = check["findings"].as_array().unwrap().iter().any(|f| f["kind"] == "text_too_long" && f["cell"] == name);
                assert_eq!(named, said.contains("too_long"), "{block} {name}: {check}");
            }
            assert!(smaller > too_long && too_long > 0, "{block} {name}: {smaller} set smaller, {too_long} too long");
        }
    }
}

/// How far the letters in cell `name`'s value reach, bottom and top, on the sheet, and its label's
/// baseline and the inner edge of the line under the cell.
fn reach(s: &Session, sheet: u64, name: &str) -> ([f64; 2], [f64; 2]) {
    let d = s.drawing("test").unwrap().clone();
    let scene = build(s, &d, sheet).unwrap().scene;
    let cell = placed(s, name);
    let inside = Aabb2 { min: cell.value_box.min - Vec2::new(0.1, 1.0), max: cell.value_box.max + Vec2::new(0.1, 0.0) };
    let block = scene.groups.iter().find(|g| g.kind == ObjectKind::TitleBlock).unwrap();
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for item in &block.items {
        let Item::Text(run) = item else { continue };
        if !inside.contains(run.origin) {
            continue;
        }
        let font = font_in(&scene.fonts, &run.font).unwrap();
        for glyph in &run.glyphs {
            for seg in font.glyphs[&glyph.id].outline.iter().flat_map(|outline| &outline.segs) {
                low = low.min(run.origin.y + glyph.rise + seg.bounds().min.y * run.scale);
                high = high.max(run.origin.y + glyph.rise + seg.bounds().max.y * run.scale);
            }
        }
    }
    ([low, high], [cell.value_box.min.y - 1.0, cell.label_at.unwrap().y])
}

/// Letters whose marks reach further than a capital, as Hindi's and Arabic's do, touch neither the label
/// over them nor the line under them, in each block (#22084): they move, then get smaller, never under
/// 2.5 mm on one line. Latin text, accents and tails too, is where the cell text rule puts it.
#[test]
fn tall_letters_touch_neither_their_label_nor_the_line_below() {
    let texts = [
        ("\u{92c}\u{93e}\u{908}\u{902} \u{92e}\u{94b}\u{91f}\u{930} \u{915}\u{940} \u{92c}\u{94d}\u{930}\u{948}\u{915}\u{947}\u{91f}", false),
        ("\u{915}\u{941}\u{930}\u{94d}\u{938}\u{940} \u{915}\u{940} \u{91f}\u{94d}\u{930}\u{948}", false),
        ("\u{625}\u{637}\u{627}\u{631} \u{627}\u{644}\u{645}\u{62d}\u{631}\u{651}\u{650}\u{643}", false),
        ("\u{c9}tag\u{e8}re gauche, Ag", true),
        ("Bracket", true),
    ];
    for block in ["built-in", "iso-7200", "compact"] {
        let (mut s, sheet) = drawing();
        run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block}));
        for name in ["title", "created_by", "legal_owner", "general_tolerances"] {
            for (text, latin) in texts {
                typed(&mut s, json!({name: text}));
                let said = notes(&mut s, name).to_string();
                if said.contains("refused") {
                    // No font on this computer has the script.
                    continue;
                }
                let ([low, high], [below, above]) = reach(&s, sheet, name);
                assert!(low >= below - 1e-6 && high <= above + 1e-6, "{block} {name} {text}: {low}..{high} in {below}..{above}");
                let set = value_caps(&s, sheet, name);
                if latin && name == "title" {
                    let own = if block == "built-in" { 3.5 } else { 5.0 };
                    let value_box = placed(&s, name).value_box;
                    assert!((set[0].1 - own).abs() < 1e-9, "{block} {text}: its own size");
                    assert!((set[0].0.origin.y - (value_box.center().y - own / 2.0)).abs() < 1e-9, "{block} {text}: its own place");
                }
            }
        }
    }
}

/// The Reference cell (#22084) reads the name of the file the drawing is in, without its extension: empty
/// until the design is saved, the last dot's part alone taken off, following a Save As at once on the
/// window's sheet as on an export's, and its own drawing file's name while the drawing is kept in one. A
/// design saved to another file then holds the drawing itself (#39388), so there it is that file's name.
/// The title stays the design's name. Text typed over it wins.
#[test]
fn the_reference_is_the_name_of_the_file_the_drawing_is_in() {
    let folder = crate::tests::Folder::new("title-block-reference");
    let (mut s, sheet) = drawing();
    let read = |s: &mut Session| {
        let cells = cells(s);
        ["title", "reference"].map(|name| cells.iter().find(|c| c["name"] == name).unwrap()["text"].as_str().unwrap().to_string())
    };
    let window = |s: &mut Session, text: &str| {
        let scene = extract(s, sheet).unwrap().scene;
        let block = scene.groups.iter().find(|g| g.kind == ObjectKind::TitleBlock).unwrap().clone();
        block.items.iter().filter(|item| matches!(item, Item::Text(run) if run.text == text)).count()
    };
    assert_eq!(read(&mut s), ["Untitled", ""]);
    let unsaved = |s: &mut Session| {
        let check = run(s, "drawing.check", json!({}));
        check["findings"].as_array().unwrap().iter().any(|f| f["cell"] == "reference" && f["field"] == "drawing.file_name")
    };
    assert!(unsaved(&mut s), "Check Drawing says a drawing not saved yet has no reference");
    // A design someone named, so a save under another name changes nothing but the file.
    (s.doc_mut().name, s.user_named) = ("Left bracket".into(), true);
    assert_eq!(window(&mut s, "Left bracket"), 1);
    for (file, stem) in [("BR-1042.sc", "BR-1042"), ("Bracket.rev2.sc", "Bracket.rev2"), ("Plate 12,5 é.sc", "Plate 12,5 é")] {
        run(&mut s, "file.save_as", json!({"path": folder.path(file)}));
        assert_eq!(read(&mut s), ["Left bracket", stem], "{file}");
        assert_eq!(window(&mut s, stem), 1, "{file}: on the window's sheet at once");
        find(&runs(&s, sheet), stem);
        // An export and a check from the window run on a copy, which has no file to save to.
        let mut copy = s.scratch_as_shown();
        assert_eq!(read(&mut copy), ["Left bracket", stem], "{file}: a copy's");
        find(&runs(&copy, sheet), stem);
        assert!(!unsaved(&mut copy), "{file}: Check Drawing on a copy");
    }
    assert!(!unsaved(&mut s));
    // Kept in a drawing file of its own, it is that file's name, and stays so when the design is saved.
    // Saved to another file, the copy holds the drawing, and the drawing file stays the original's.
    run(&mut s, "drawing.save_file", json!({"path": folder.path("Shop print.scdwg")}));
    assert_eq!(read(&mut s), ["Left bracket", "Shop print"]);
    assert_eq!(read(&mut s.scratch_as_shown()), ["Left bracket", "Shop print"]);
    assert_eq!(window(&mut s, "Shop print"), 1);
    run(&mut s, "file.save", json!({}));
    assert_eq!(read(&mut s), ["Left bracket", "Shop print"]);
    run(&mut s, "file.save_as", json!({"path": folder.path("Elsewhere.sc")}));
    assert_eq!(read(&mut s), ["Left bracket", "Elsewhere"]);
    assert_eq!(read(&mut s.scratch_as_shown()), ["Left bracket", "Elsewhere"]);
    assert_eq!(window(&mut s, "Elsewhere"), 1);
    typed(&mut s, json!({"reference": "BR-7"}));
    assert_eq!(read(&mut s), ["Left bracket", "BR-7"]);
    // Each opened again, the copy and the drawing file read their own names.
    typed(&mut s, json!({"reference": null}));
    run(&mut s, "file.save", json!({}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": folder.path("Shop print.scdwg")}));
    assert_eq!(read(&mut opened), ["Left bracket", "Shop print"]);
    let mut copy = Session::default();
    run(&mut copy, "doc.open", json!({"path": folder.path("Elsewhere.sc")}));
    run(&mut copy, "drawing.open", json!({"drawing": solidcraft_doc::ids::encode(s.drawing("test").unwrap().id)}));
    assert_eq!(read(&mut copy), ["Left bracket", "Elsewhere"]);
}

/// A note in a view that shows the drawing's file name is read again after a save under another one, which
/// changes nothing of the document (#22084).
#[test]
fn a_views_note_follows_the_files_name() {
    let folder = crate::tests::Folder::new("title-block-reference-note");
    let (mut s, sheet) = drawing();
    (s.doc_mut().name, s.user_named) = ("Left bracket".into(), true);
    run(&mut s, "file.save_as", json!({"path": folder.path("First.sc")}));
    let front = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [150.0, 150.0]}))["view"].clone();
    let content = json!([{"field": {"source": "drawing", "key": "file_name"}}]);
    run(&mut s, "drawing.note.add", json!({"anchor": {"view": front}, "at": [0, -20], "content": content}));
    let drawn = |s: &mut Session| {
        // The views first, then what is on them: what waits is known only after each step.
        extract(s, sheet).unwrap();
        let scene = loop {
            let more = step(s);
            let shown = extract(s, sheet).unwrap();
            if !more && !shown.waiting_for_fonts {
                break shown.scene;
            }
            std::thread::yield_now();
        };
        let notes = scene.groups.iter().filter(|g| g.kind == ObjectKind::Note);
        notes.flat_map(|g| &g.items).filter_map(|item| if let Item::Text(run) = item { Some(run.text.clone()) } else { None }).collect::<Vec<_>>()
    };
    assert_eq!(drawn(&mut s), ["First"]);
    run(&mut s, "file.save_as", json!({"path": folder.path("Second.sc")}));
    assert_eq!(drawn(&mut s), ["Second"]);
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

/// A change of the drawing's date format shows on the window's sheet at once where there is no date yet: the
/// format printed under the empty date changes, though no cell's value and no font does (#22084).
#[test]
fn an_empty_dates_format_follows_a_change_on_the_windows_sheet() {
    let (mut s, sheet) = drawing();
    let shown = |s: &mut Session| {
        extract(s, sheet).unwrap();
        while step(s) {}
        let shown = extract(s, sheet).unwrap();
        let block = shown.scene.groups.iter().find(|g| g.kind == ObjectKind::TitleBlock).unwrap().clone();
        let texts = block.items.iter().filter_map(|item| if let Item::Text(run) = item { Some(run.text.clone()) } else { None });
        texts.filter(|text| text.contains("YYYY")).collect::<Vec<_>>()
    };
    assert_eq!(shown(&mut s), ["YYYY-MM-DD"]);
    run(&mut s, "drawing.set", json!({"dates": "day_month_year_slash"}));
    assert_eq!(shown(&mut s), ["DD/MM/YYYY"]);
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

/// The built-in block's labels print in the drawing's language (#19884), on the window's sheet as
/// on an export's, and a change of the language reprints them. A label someone typed prints as
/// typed in every language, and a word no catalog has prints its English.
#[test]
fn the_built_in_labels_print_in_the_drawings_language_and_typed_ones_as_typed() {
    crate::paper_words::install_test_catalogs();
    let (mut s, sheet) = drawing();
    let window = |s: &mut Session| {
        let scene = extract(s, sheet).unwrap().scene;
        let block = scene.groups.iter().find(|g| g.kind == ObjectKind::TitleBlock).unwrap().clone();
        block.items.into_iter().filter_map(|item| if let Item::Text(run) = item { Some(run.text) } else { None }).collect::<Vec<_>>()
    };
    assert!(window(&mut s).iter().any(|text| text == "Title"), "English by default");
    run(&mut s, "drawing.set", json!({"language": "fr"}));
    let drawn = runs(&s, sheet);
    near(find(&drawn, "Titre").origin, placed(&s, "title").label_at.unwrap());
    find(&drawn, "Propriétaire légal");
    find(&drawn, "Approved by");
    assert!(!drawn.iter().any(|r| r.text == "Title" || r.text == "Legal owner"));
    assert_eq!(window(&mut s), drawn.iter().map(|r| r.text.clone()).collect::<Vec<_>>(), "the window's sheet is the export's");
    run(&mut s, "drawing.set", json!({"language": "de"}));
    let reprinted = window(&mut s);
    assert!(reprinted.iter().any(|text| text == "Titel") && reprinted.iter().any(|text| text == "Rechtlicher Eigentümer"), "{reprinted:?}");
    assert!(!reprinted.iter().any(|text| text == "Titre"));
    // A label typed over the built-in one is kept as typed, saved as a plain string, in each language.
    let mut block = serde_json::to_value(s.drawing("test").unwrap().sheets[0].title_block.as_ref().unwrap()).unwrap();
    let title = block["cells"].as_array_mut().unwrap().iter_mut().find(|cell| cell["name"] == "title").unwrap();
    assert_eq!(title["label"]["text"], json!({"message": "drawing.paper.cell.title"}));
    title["label"]["text"] = json!("Benennung");
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block}));
    for language in ["de", "fr", "en"] {
        run(&mut s, "drawing.set", json!({"language": language}));
        near(find(&runs(&s, sheet), "Benennung").origin, placed(&s, "title").label_at.unwrap());
    }
    let saved = serde_json::to_value(s.drawing("test").unwrap().sheets[0].title_block.as_ref().unwrap()).unwrap();
    assert_eq!(saved["cells"].as_array().unwrap().iter().find(|cell| cell["name"] == "title").unwrap()["label"]["text"], "Benennung");
}

/// The title block 0.69.0 saved prints as it did in every language (#19884): its labels, and the note and
/// document type its part template typed over their cells, were saved as English text. So they read as
/// typed text, print in English whatever the drawing's language, and save again as they were.
#[test]
fn a_sheet_saved_before_built_in_words_prints_and_saves_as_it_did() {
    crate::paper_words::install_test_catalogs();
    // A named design: the name nobody gave one follows a language that is set, as a new drawing's.
    let (mut s, sheet, file) = saved_by_0_69_0(|design| design["name"] = json!("Bracket"));
    let before = runs(&s, sheet);
    run(&mut s, "drawing.set", json!({"language": "fr"}));
    let after = runs(&s, sheet);
    find(&after, "Title");
    find(&after, "Bracket");
    find(&after, "Part drawing");
    assert!(!after.iter().any(|r| r.text == "Titre" || r.text == "Plan de pièce" || r.text.starts_with("Sauf")));
    // The Language cell shows the drawing's language by design (EN, then FR): every other run is as it was.
    let language = placed(&s, "language").rect;
    // The material and the mass of a part that has none print only until then.
    assert_eq!((before.iter().filter(|r| of_no_material(r)).count(), after.iter().filter(|r| of_no_material(r)).count()), (2, 0));
    let others = |runs: Vec<TextRun>| runs.into_iter().filter(|r| !language.contains(r.origin) && !of_no_material(r)).collect::<Vec<_>>();
    assert_eq!(others(after), others(before), "the same runs in French as in English");
    let saved: Value = serde_json::from_str(&s.drawing("test").unwrap().to_json().unwrap()).unwrap();
    for key in ["title_block", "title_block_overrides"] {
        assert_eq!(saved["sheets"][0][key], file["sheets"][0][key], "{key}: saved as 0.69.0 wrote it");
    }
}

/// A built-in template's general tolerances and document type print in the drawing's language
/// (#19884) on a drawing from each built-in template, and a change of the language reprints them, on
/// the window's sheet as on an export's. A note someone typed over the cell prints as typed in every
/// language and saves as plain text; the document type beside it stays the built-in message.
#[test]
fn a_templates_note_and_type_print_in_the_drawings_language_and_typed_ones_as_typed() {
    use solidcraft_doc::drawing::template::{self, ASSEMBLY_NOTE, ASSEMBLY_TYPE};

    crate::paper_words::install_test_catalogs();
    let (mut s, _) = drawing();
    let shown = |s: &mut Session, name: &str| cells(s).into_iter().find(|c| c["name"] == name).unwrap()["text"].clone();
    // The open drawing's first sheet's block, its runs one space apart: a note wraps to several runs.
    let sheet = |s: &Session| s.drawing("test").unwrap().sheets[0].id;
    let printed = |s: &Session| runs(s, sheet(s)).into_iter().map(|r| r.text).collect::<Vec<_>>().join(" ");
    for name in template::BUILT_INS {
        run(&mut s, "drawing.close", json!({}));
        run(&mut s, "drawing.create", json!({"template": name, "name": name, "language": "fr"}));
        let (note, kind) = if template::assembly(name) == Some(true) {
            let note =
                "Sauf indication contraire : positions d'assemblage ±0.5 mm, angles ±1°. Les tolérances des pièces figurent sur les plans de pièces.";
            (note, "Assemblage")
        } else {
            ("Sauf indication contraire : linéaire ±0.2 mm, angles ±0.5°. Casser les arêtes vives 0.2 mm.", "Plan de pièce")
        };
        assert_eq!((shown(&mut s, "general_tolerances"), shown(&mut s, "document_type")), (json!(note), json!(kind)), "{name}");
        let text = printed(&s);
        // The assembly's note is longer than its cell holds, so its end may be cut.
        assert!(text.contains("Sauf indication contraire") && text.contains(kind) && !text.contains("Unless stated"), "{name}: {text}");
    }
    let window = |s: &mut Session| {
        let at = sheet(s);
        let scene = extract(s, at).unwrap().scene;
        let block = scene.groups.iter().find(|g| g.kind == ObjectKind::TitleBlock).unwrap().clone();
        block.items.into_iter().filter_map(|item| if let Item::Text(run) = item { Some(run.text) } else { None }).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(window(&mut s), printed(&s), "the window's sheet is the export's");
    // The last drawing made, an assembly's: back in English, then a note typed over the built-in one.
    assert!(template::BUILT_INS.last().is_some_and(|name| template::assembly(name) == Some(true)));
    let last = (ASSEMBLY_NOTE, ASSEMBLY_TYPE);
    let english = |id: &str| json!(crate::paper_words::english(id).unwrap());
    run(&mut s, "drawing.set", json!({"language": "en"}));
    assert_eq!((shown(&mut s, "general_tolerances"), shown(&mut s, "document_type")), (english(last.0), english(last.1)), "reprinted");
    assert!(window(&mut s).contains(english(last.1).as_str().unwrap()), "reprinted on the window's sheet");
    typed(&mut s, json!({"general_tolerances": "ISO 2768-mK"}));
    for language in ["fr", "de", "en"] {
        run(&mut s, "drawing.set", json!({"language": language}));
        assert_eq!(shown(&mut s, "general_tolerances"), json!("ISO 2768-mK"), "{language}");
        assert!(printed(&s).contains("ISO 2768-mK"), "{language}");
    }
    run(&mut s, "drawing.set", json!({"language": "fr"}));
    assert_eq!(shown(&mut s, "document_type"), json!("Assemblage"), "the type beside it is still built in");
    let saved = serde_json::to_value(&s.drawing("test").unwrap().sheets[0].title_block_overrides).unwrap();
    assert_eq!(saved, json!({"document_type": {"message": last.1}, "general_tolerances": "ISO 2768-mK"}));
}

/// An untitled design's Title cell prints its default name in the drawing's language (#19884), as the
/// design's tab shows it, and so does the ISO 7200 block's identification number, which reads the name
/// without a part number; a change of the language reprints it. A name someone typed prints as typed, even one that is
/// another language's word for Untitled, or Untitled in other capitals.
#[test]
fn an_untitled_designs_title_prints_in_the_drawings_language_and_a_typed_name_as_typed() {
    crate::paper_words::install_test_catalogs();
    let (mut s, sheet) = iso_7200_drawing();
    let source = solidcraft_doc::ids::encode(s.drawing("test").unwrap().sources[0].id);
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "documents": {"source": source, "component": 0}}));
    assert_eq!(s.doc.name, "Untitled");
    let count = |s: &Session, text: &str| runs(s, sheet).iter().filter(|r| r.text == text).count();
    assert_eq!(count(&s, "Untitled"), 2, "English: the title and the identification number");
    for (language, printed) in [("fr", "Sans titre"), ("de", "Ohne Titel"), ("en", "Untitled")] {
        run(&mut s, "drawing.set", json!({"language": language}));
        assert_eq!(count(&s, printed), 2, "{language}");
        let title = cells(&mut s).into_iter().find(|c| c["name"] == "title").unwrap();
        assert_eq!(title["text"], printed, "drawing.inspect lists what the sheet prints");
    }
    for typed in ["Sans titre", "untitled"] {
        s.doc_mut().name = typed.into();
        for language in ["de", "fr"] {
            run(&mut s, "drawing.set", json!({"language": language}));
            assert_eq!(count(&s, typed), 2, "{language}: `{typed}` is typed");
            assert_eq!(count(&s, "Ohne Titel") + count(&s, "Untitled"), 0, "{language}: `{typed}`");
        }
    }
}

/// A word a drawing prints that someone can type over (#19884, plan §5): a title block cell's label,
/// or the text typed over its value, by the cell's name; a table column's heading, by the table's id
/// and the column's name; a view label's words before its letter, or before its scale.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum WordField {
    Label(String),
    Override(String),
    Heading(u64, String),
    ViewWords(u64),
    ScaleWords(u64),
}

impl WordField {
    /// Its kind, as the property test sweeps them.
    fn kind(&self) -> usize {
        match self {
            WordField::Label(_) => 0,
            WordField::Override(_) => 1,
            WordField::Heading(..) => 2,
            WordField::ViewWords(_) => 3,
            WordField::ScaleWords(_) => 4,
        }
    }
}

/// The languages of the paper words' pending catalog (`assets/locales/pending/drawing-paper-text.json`),
/// as a drawing's `language` names them.
const PAPER_LANGUAGES: [&str; 11] = ["en", "ar", "de", "fr", "he", "ja", "ko", "ru", "vi", "zh", "zh-TW"];

/// Every word of `d`'s first sheet, its tables and its views, as saved.
fn word_fields(d: &Drawing) -> BTreeMap<WordField, PaperText> {
    let mut fields = BTreeMap::new();
    let sheet = &d.sheets[0];
    for cell in sheet.title_block.iter().flat_map(|block| &block.cells) {
        if let Some(label) = &cell.label {
            fields.insert(WordField::Label(cell.name.clone()), label.text.clone());
        }
    }
    for (cell, text) in &sheet.title_block_overrides {
        fields.insert(WordField::Override(cell.clone()), text.clone());
    }
    for table in d.tables.iter() {
        for column in &table.table.columns {
            fields.insert(WordField::Heading(table.id, column.name.clone()), column.heading.clone());
        }
    }
    for view in &d.views {
        if let Some(label) = &view.label {
            fields.insert(WordField::ViewWords(view.id), label.words.clone());
            fields.insert(WordField::ScaleWords(view.id), label.scale_words.clone());
        }
    }
    fields
}

/// Types `text` over `field` of the open drawing by the command a user's edit runs: the title block
/// as `drawing.sheet.set` takes it, a cell's text, a table's columns as `drawing.table.edit` takes
/// them, a view label's part. Whether it was taken; a refusal is never an internal error.
fn type_word(s: &mut Session, field: &WordField, text: &str) -> bool {
    let d = s.drawing("test").unwrap().clone();
    let (id, p) = match field {
        WordField::Label(cell) => {
            let mut block = serde_json::to_value(d.sheets[0].title_block.as_ref().unwrap()).unwrap();
            let named = block["cells"].as_array_mut().unwrap().iter_mut().find(|c| c["name"] == cell.as_str()).unwrap();
            named["label"]["text"] = json!(text);
            ("drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block}))
        }
        WordField::Override(cell) => {
            let cells: serde_json::Map<String, Value> = [(cell.clone(), json!(text))].into_iter().collect();
            ("drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": cells}))
        }
        WordField::Heading(table, column) => {
            let mut columns = serde_json::to_value(&d.tables.by_id(*table).unwrap().table.columns).unwrap();
            let named = columns.as_array_mut().unwrap().iter_mut().find(|c| c["name"] == column.as_str()).unwrap();
            named["heading"] = json!(text);
            ("drawing.table.edit", json!({"table": solidcraft_doc::ids::encode(*table), "set": {"columns": columns}}))
        }
        WordField::ViewWords(view) => ("drawing.view.edit", json!({"view": solidcraft_doc::ids::encode(*view), "set": {"label": {"words": text}}})),
        WordField::ScaleWords(view) => {
            ("drawing.view.edit", json!({"view": solidcraft_doc::ids::encode(*view), "set": {"label": {"scale_words": text}}}))
        }
    };
    let r = s.execute(id, &p);
    assert!(!matches!(r, Err(crate::EngineError::Internal(..))), "{id} {field:?}: {r:?}");
    r.is_ok()
}

/// Whether the drawing's own rule refuses `text` over `field` of `d`: a label, a heading and a view
/// label's words are one line of at most 4096 bytes without a control character
/// (`cell::check_label`); the texts typed over a block's cells, the built-in messages' ids among
/// them, hold 4096 bytes in all, with no control character but a line break (`cell::check_text`).
fn may_refuse(d: &Drawing, field: &WordField, text: &str) -> bool {
    match field {
        WordField::Override(cell) => {
            let others: usize = d.sheets[0].title_block_overrides.iter().filter(|(name, _)| *name != cell).map(|(_, over)| over.saved_bytes()).sum();
            others + text.len() > MAX_TEXT_BYTES || text.chars().any(|c| c.is_control() && c != '\n')
        }
        _ => text.len() > MAX_TEXT_BYTES || text.chars().any(char::is_control),
    }
}

/// What `field` of `d`, saved as `saved`, prints in `language`, read where the sheet reads it: a
/// label and a scale's words by [`crate::paper_words::resolve`], which laying out the title block and
/// a view label call; a cell's text as [`shown`] gives it; a heading from its table's layout; a view's
/// words from its label's text ([`Drawing::label_text`]).
fn printed_word(s: &Session, d: &Drawing, field: &WordField, saved: &PaperText, language: &str) -> String {
    let words = |text: &PaperText| crate::paper_words::resolve(language, text).into_owned();
    match field {
        WordField::Label(_) | WordField::ScaleWords(_) => words(saved),
        WordField::Override(cell) => {
            let mut local = d.clone();
            local.language = language.to_string();
            let state = s.model.state();
            let mut tree = Tree::new(&s.doc, &state);
            shown(s, &mut tree, &local, 0).into_iter().find(|shown| shown.name == *cell).unwrap().text
        }
        WordField::Heading(table, column) => {
            let table = &d.tables.by_id(*table).unwrap().table;
            let printed: Vec<_> = table.columns.iter().filter(|c| c.printed).collect();
            // A column the table doesn't print (a parts list's ballooned column) has no heading on paper.
            let Some(at) = printed.iter().position(|c| c.name == *column) else { return words(saved) };
            let laid = table.layout(&[], Vec2::ZERO, &|_, _| 1.0, &|heading| crate::paper_words::resolve(language, heading)).unwrap();
            laid.heading.cells[at].lines.iter().map(|line| line.text.as_str()).collect::<Vec<_>>().join("\n")
        }
        WordField::ViewWords(view) => {
            let letter = &d.view(*view).unwrap().label.as_ref().unwrap().letter;
            let Some(text) = d.label_text(*view, &|text| crate::paper_words::resolve(language, text)) else { return words(saved) };
            // Its first line is its words and letter (`VIEW A`), or its letter alone.
            let first = text.split('\n').next().unwrap_or_default();
            first.strip_suffix(&format!(" {letter}")).unwrap_or(if first == letter.as_str() { "" } else { first }).to_string()
        }
    }
}

/// The hostile shapes of text someone can type: empty and blank text, line breaks and other control
/// characters, every built-in message's id and English and near misses of it, the words of every
/// installed catalog (the pseudo-language's wrapped ones too), each script the catalog's languages
/// write, combining marks and format characters, and text at the 4096-byte limit and over it.
/// Sorted, once each, so the generator picks the same every run.
fn hostile_words() -> Vec<String> {
    let blank = ["", " ", "   ", "\u{a0}", "\u{3000}", "\n", "a\nb", "\r\n", "\t", "\u{0}", "\u{7}", "\u{1b}[31mred", "\u{7f}", "\u{85}"];
    // A message's saved form, and an id no catalog has, typed as text.
    let saved = ["{\"message\": \"drawing.paper.cell.title\"}", "{\"message\":\"x\"}", "drawing.paper.no_such_word"];
    // Latin, Cyrillic, Arabic, Hebrew, Chinese, Japanese, Korean and Vietnamese script, and two
    // directions in one text.
    let scripts = ["Werkstoff", "Matière", "Материал", "ИЗМ.", "المادة", "חומר", "材料", "材質", "재료", "Vật liệu", "Part חומר 12", "مادة 42 mm"];
    // Combining marks, joiners, a direction mark and override, a byte order mark, an emoji sequence.
    let marks = ["Mate\u{301}riau", "T\u{336}i\u{337}tle", "Title\u{200d}", "\u{200c}", "\u{200f}Title", "\u{202e}eltiT", "\u{feff}Title", "👩‍🔧"];
    let mut words: BTreeSet<String> = blank.into_iter().chain(saved).chain(scripts).chain(marks).map(str::to_string).collect();
    for (id, english) in crate::paper_words::MESSAGES {
        words.extend([id.to_string(), english.to_string(), english.to_lowercase(), format!(" {english}")]);
    }
    for catalog in solidcraft_ui_text::locales() {
        words.extend(catalog.messages().values().cloned());
    }
    words.extend([MAX_TEXT_BYTES, MAX_TEXT_BYTES + 1].map(|bytes| "W".repeat(bytes)));
    words.extend([MAX_TEXT_BYTES / 3, MAX_TEXT_BYTES / 3 + 1].map(|chars| "材".repeat(chars)));
    words.into_iter().collect()
}

/// Each of `languages` in turn by `drawing.set`, as Drawing Settings changes it: every word in
/// `typed` is saved as typed text and prints as typed; every other word is still the one the drawing
/// was `made` with, and a built-in message prints in the language, its English wrapped in the
/// pseudo-language. Then the drawing saved and opened again has every word as it was.
fn every_word_checked(s: &mut Session, made: &BTreeMap<WordField, PaperText>, typed: &BTreeMap<WordField, String>, languages: &[&str]) {
    use crate::paper_words::{PSEUDO, PSEUDO_CLOSE, PSEUDO_OPEN, english};

    for language in languages {
        run(s, "drawing.set", json!({"language": language}));
        let d = s.drawing("test").unwrap().clone();
        assert_eq!(d.language, *language);
        let saved = word_fields(&d);
        assert!(typed.keys().all(|field| saved.contains_key(field)), "no word typed is lost");
        for (field, now) in &saved {
            let printed = printed_word(s, &d, field, now, language);
            let Some(text) = typed.get(field) else {
                assert_eq!(Some(now), made.get(field), "{field:?}: nobody typed it");
                let expected = match now.message() {
                    Some(id) if *language == PSEUDO => format!("{PSEUDO_OPEN}{}{PSEUDO_CLOSE}", english(id).unwrap()),
                    _ => crate::paper_words::resolve(language, now).into_owned(),
                };
                assert_eq!(printed, expected, "{field:?} in {language}");
                continue;
            };
            assert_eq!(*now, PaperText::typed(text.as_str()), "{field:?}");
            assert_eq!(printed, *text, "{field:?} in {language}");
        }
    }
    let d = s.drawing("test").unwrap().clone();
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(word_fields(&reopened), word_fields(&d), "saved and opened, every word as it was");
}

/// Text someone types over a drawing's words prints exactly as typed in every language of the paper
/// words' catalog, and only built-in messages translate (#19884, plan §5). Every hostile shape
/// ([`hostile_words`]) is typed over every kind of word (a title block label, a cell's text, a table
/// heading, a view label's words and its scale's words), each over a field of its kind a seeded
/// generator picks, then random pairs of them; before an edit the generator may change the drawing's
/// language. An edit is refused only by its field's own rule, and a refused edit changes nothing. A
/// word taken is saved as typed text, never as a message, even when it is a message's id, English or
/// translation, and prints exactly as typed in every language. Every so often, and at the end, each
/// language is set by `drawing.set` and every word read again: typed words as typed, the rest the
/// built-in messages the drawing was made with, printed in that language; then saved and opened.
#[test]
fn typed_words_print_as_typed_in_every_language_and_only_built_in_ones_translate() {
    crate::paper_words::install_test_catalogs();
    let (mut s, sheet) = drawing();
    let on = solidcraft_doc::ids::encode(sheet);
    run(&mut s, "drawing.table.add", json!({"sheet": on, "kind": "parts_list"}));
    run(&mut s, "drawing.table.add", json!({"sheet": on, "kind": "revision"}));
    let front = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [150.0, 150.0]}))["view"].clone();
    run(&mut s, "drawing.view.projected", json!({"parent": front, "side": "above", "place": {"at": [150.0, 230.0]}}));
    let made = word_fields(s.drawing("test").unwrap());
    // Each kind's fields; a cell's text can be typed over any text cell, one with none typed yet too.
    let cells: Vec<String> = {
        let d = s.drawing("test").unwrap();
        let state = s.model.state();
        let mut tree = Tree::new(&s.doc, &state);
        shown(&s, &mut tree, d, 0).into_iter().map(|cell| cell.name).collect()
    };
    let mut kinds: [Vec<WordField>; 5] = Default::default();
    for field in made.keys().cloned().chain(cells.into_iter().map(WordField::Override)) {
        let kind = &mut kinds[field.kind()];
        if !kind.contains(&field) {
            kind.push(field);
        }
    }
    assert!(kinds.iter().all(|fields| !fields.is_empty()), "every kind of word: {kinds:?}");
    let d = s.drawing("test").unwrap().clone();
    let lettered = |field: &WordField| matches!(field, WordField::ViewWords(view) if d.label_text(*view, &|text| crate::paper_words::resolve("en", text)).is_some());
    assert!(kinds[3].iter().any(lettered), "a view label printed with its letter");

    let mut state = 19884_u64;
    let mut next = move |n: usize| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((state >> 33) % n.max(1) as u64) as usize
    };
    let languages: Vec<&str> = PAPER_LANGUAGES.into_iter().chain([crate::paper_words::PSEUDO]).collect();
    let texts = hostile_words();
    let mut cases: Vec<(usize, String)> = texts.iter().flat_map(|text| (0..kinds.len()).map(move |kind| (kind, text.clone()))).collect();
    for _ in 0..80 {
        let kind = next(kinds.len());
        let pair = format!("{}{}", texts[next(texts.len())], texts[next(texts.len())]);
        cases.push((kind, pair));
    }
    let mut typed: BTreeMap<WordField, String> = BTreeMap::new();
    let (mut taken, mut refused) = (0, 0);
    for (case, (kind, text)) in cases.iter().enumerate() {
        if case > 0 && case.is_multiple_of(150) {
            every_word_checked(&mut s, &made, &typed, &languages);
        }
        if next(3) == 0 {
            run(&mut s, "drawing.set", json!({"language": languages[next(languages.len())]}));
        }
        let fields = &kinds[*kind];
        let field = &fields[next(fields.len())];
        let before = (**s.drawing("test").unwrap()).clone();
        let refusable = may_refuse(&before, field, text);
        let took = type_word(&mut s, field, text);
        assert_eq!(took, !refusable, "{field:?} {text:?} in {}: refused only by its rule", before.language);
        let d = s.drawing("test").unwrap().clone();
        if !took {
            assert!(*d == before, "{field:?} {text:?}: a refused edit changes nothing");
            refused += 1;
            continue;
        }
        taken += 1;
        typed.insert(field.clone(), text.clone());
        let saved = word_fields(&d);
        assert_eq!(saved[field], PaperText::typed(text.as_str()), "{field:?} {text:?}: saved as typed text, never as a message");
        for language in &languages {
            assert_eq!(printed_word(&s, &d, field, &saved[field], language), *text, "{field:?} {text:?} in {language}");
        }
    }
    every_word_checked(&mut s, &made, &typed, &languages);
    assert!(taken > cases.len() / 2 && refused > 0, "{taken} taken, {refused} refused of {}", cases.len());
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
    runs(s, sheet.id)
        .into_iter()
        .filter(|r| match text.align.on_paper(false) {
            // The run's own width: a value too wide for its box is set smaller or on two rows, each in the middle.
            solidcraft_geom::cell::HAlign::Centre => {
                let own = r.glyphs.last().map_or(0.0, |g| g.x + g.advance);
                (r.origin.x + own / 2.0 - value_box.center().x).abs() < 1e-9 && value_box.contains(r.origin)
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

/// A part too light for the cell's decimals prints two significant digits, never zero: an 8 mm steel cube is 4.0 g.
#[test]
fn mass_cell_never_prints_a_small_part_as_zero() {
    let (mut s, _sheet) = mass_drawing(8.0, 8.0, 8.0, Some("Steel"));
    assert_eq!(inspect_cell_on(&mut s, 0, "mass"), "0.0040 kg");
    assert_eq!(paper_cell_runs_on(&s, 0, "mass"), "0.0040 kg");
    let (mut s, _sheet) = mass_drawing(1.2, 1.2, 1.2, Some("Steel"));
    for (unit, expected) in [("kg", "0.000014 kg"), ("g", "0.014 g"), ("auto", "0.014 g"), ("both", "0.014 g (0.000014 kg)")] {
        run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block_with_mass_unit(Some(unit))}));
        assert_eq!(inspect_cell_on(&mut s, 0, "mass"), expected, "unit={unit}");
    }
}

/// A drawing's mass takes its decimal mark, its drafting profile's (#19884), on paper and in
/// `drawing.inspect`: a profile that writes a comma writes one, and the drawing's language alone
/// changes nothing, so an older French drawing prints as it did. Its material is as typed.
#[test]
fn mass_cell_writes_the_drawings_decimal_mark() {
    let (mut s, _sheet) = mass_drawing(100.0, 10.0, 10.0, Some("PLA"));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block_with_mass_unit(Some("both"))}));
    for (profile, language, expected) in [
        ("iso_decimal_point", "fr", "12.4 g (0.0124 kg)"),
        ("iso_129_1", "fr", "12,4 g (0,0124 kg)"),
        ("iso_129_1", "en-GB", "12,4 g (0,0124 kg)"),
        ("asme_y14_5", "en-GB", "12.4 g (0.0124 kg)"),
    ] {
        run(&mut s, "drawing.set", json!({"profile": profile, "language": language}));
        assert_eq!(inspect_cell_on(&mut s, 0, "mass"), expected, "{profile} {language}");
        assert_eq!(inspect_cell_on(&mut s, 0, "material"), "PLA", "{profile} {language}");
    }
    run(&mut s, "drawing.set", json!({"profile": "iso_129_1"}));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block_with_mass_unit(Some("kg"))}));
    assert_eq!(paper_cell_runs_on(&s, 0, "mass"), "0,01 kg");
}

/// The Title is the description of what the sheet documents, the design's or its component's, and the name while there is
/// none (#22084). It follows either at once. A long one goes on a second row and gets smaller, whole, and says when it
/// is too long; the ISO 7200 block's Title is the name as ever, and so is the one of a block saved before.
#[test]
fn the_title_is_the_description_and_the_name_while_there_is_none() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Bracket"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Lug"}));
    run(&mut s, "component.rename", json!({"component": 0, "name": "Test stand"}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let source = solidcraft_doc::ids::encode(s.drawing("test").unwrap().sources[0].id);
    let bracket = s.doc.components[0].id;
    let shows = |s: &mut Session, component: u64| {
        run(s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "documents": {"source": source, "component": component}}));
        inspect_cell_on(s, 0, "title")
    };
    assert_eq!((shows(&mut s, 0), shows(&mut s, bracket)), ("Test stand".to_string(), "Bracket".to_string()));
    run(&mut s, "document.metadata.set", json!({"values": {"description": "Stand for the wheel test"}}));
    run(&mut s, "component.metadata.set", json!({"component": "Bracket", "description": "Mounting bracket, left"}));
    assert_eq!((shows(&mut s, 0), shows(&mut s, bracket)), ("Stand for the wheel test".to_string(), "Mounting bracket, left".to_string()));
    assert_eq!(notes(&mut s, "title"), Value::Null);

    let long = "Mounting bracket for the left rear wheel sensor, with two slotted holes for adjusting it in height, anodized";
    let mut last = f64::INFINITY;
    for text in [&long[..47], long, &[long; 6].join(", ")] {
        run(&mut s, "component.metadata.set", json!({"component": "Bracket", "description": text}));
        let set = value_caps(&s, sheet, "title");
        assert_eq!(set.iter().map(|(run, _)| run.text.as_str()).collect::<Vec<_>>().join(" "), text, "whole");
        let cap = set.iter().map(|(_, cap)| *cap).fold(f64::INFINITY, f64::min);
        assert!(cap <= last, "{cap} after {last}");
        assert_eq!(notes(&mut s, "title").to_string().contains("too_long"), cap < 1.8 - 1e-6, "{cap} mm: {text}");
        last = cap;
    }
    assert!(last < 1.8, "the longest is too long");
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": "iso-7200"}));
    assert_eq!(inspect_cell_on(&mut s, 0, "title"), "Bracket");
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": "built-in"}));
    run(&mut s, "component.metadata.set", json!({"component": "Bracket", "description": null}));
    assert_eq!(inspect_cell_on(&mut s, 0, "title"), "Bracket", "none again");
}

/// The gap under each label of the built-in block (#22084), from its baseline to the top of the value's capitals: the
/// same in the top row, whose text runs down from the label, as in the rows of 10 mm. A date stands as far from
/// its label as from the format under it, and that as far from the line. Text that needs the room has it.
#[test]
fn every_value_stands_as_far_under_its_label() {
    let (mut s, sheet) = drawing();
    typed(&mut s, json!({"legal_owner": "Example Works", "material": "Steel", "finish": "None", "date_of_issue": "2026-12-24"}));
    let gap = |s: &Session, name: &str, cap: f64| {
        let first = value_caps(s, sheet, name).into_iter().map(|(run, _)| run.origin.y).fold(f64::NEG_INFINITY, f64::max);
        placed(s, name).label_at.unwrap().y - first - cap
    };
    let row_below = gap(&s, "material", 2.5);
    for name in ["legal_owner", "general_tolerances", "finish"] {
        assert!((gap(&s, name, 2.5) - row_below).abs() < 0.1, "{name}: {} mm, {row_below} below", gap(&s, name, 2.5));
    }
    let drawn = runs(&s, sheet);
    let (date, format) = (find(&drawn, "2026-12-24").origin.y, find(&drawn, "YYYY-MM-DD").origin.y);
    let gaps = [gap(&s, "date_of_issue", 2.5), date - format - 1.8, format - placed(&s, "date_of_issue").rect.min.y];
    assert!(gaps.iter().all(|gap| (0.8..=1.0).contains(gap)), "label to date, date to format, format to line: {gaps:?}");
    // Two rows have the room for it too.
    typed(&mut s, json!({"legal_owner": "One\nTwo"}));
    let two = gap(&s, "legal_owner", 2.5);
    assert!((two - row_below).abs() < 0.1, "{two}");
    assert_eq!(notes(&mut s, "legal_owner"), Value::Null);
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
/// `drawing.inspect`, while material remains "PLA". On paper it is whole, in the built-in
/// 30 mm cell too.
#[test]
fn mass_cell_both_shows_grams_and_kilograms() {
    let (mut s, _sheet) = mass_drawing(100.0, 10.0, 10.0, Some("PLA"));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block_with_mass_unit(Some("both"))}));
    assert_eq!(inspect_cell_on(&mut s, 0, "mass"), "12.4 g (0.0124 kg)");
    assert_eq!(paper_cell_runs_on(&s, 0, "mass"), "12.4 g (0.0124 kg)");
    assert_eq!(inspect_cell_on(&mut s, 0, "material"), "PLA");
}

/// A part with no material chosen has no material and no mass on its sheet (#22084), as the default one says
/// nothing of a real part: "Default" and a weight at 1.29 g/cm³ would mislead. With a material, both show.
#[test]
fn a_part_without_a_material_prints_neither_a_material_nor_a_mass() {
    let (mut s, _sheet) = mass_drawing(100.0, 10.0, 12.4 / 1.29, None);
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block_with_mass_unit(Some("g"))}));
    for name in ["mass", "material"] {
        assert_eq!((inspect_cell_on(&mut s, 0, name), paper_cell_runs_on(&s, 0, name)), (String::new(), String::new()), "{name}");
    }
    // A mass typed over the cell is the user's word.
    typed(&mut s, json!({"mass": "about 12 g"}));
    assert_eq!(inspect_cell_on(&mut s, 0, "mass"), "about 12 g");
    typed(&mut s, json!({"mass": null}));

    let drawing_id = solidcraft_doc::ids::encode(s.drawing("test").unwrap().id);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "material.assign", json!({"bodies": ["Part"], "material": "Steel"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing_id}));
    assert_eq!((inspect_cell_on(&mut s, 0, "mass"), paper_cell_runs_on(&s, 0, "mass")), ("75.5 g".into(), "75.5 g".into()));
    assert_eq!(inspect_cell_on(&mut s, 0, "material"), "Steel");
}

/// What the title block, a parts list and Check Drawing say of an assembly by what its bodies are made of
/// (#22084): with one of them of no material the whole has neither a material nor a mass, its row in the list
/// has neither, and Check Drawing names it. A material typed for the part prints, and still gives no mass; one
/// the design hasn't got prints by its name, and Check Drawing says so. A body left out of the mass is not
/// asked. With a material on each, everything shows and nothing is found.
#[test]
fn a_body_without_a_material_empties_the_mass_and_is_named_by_the_check() {
    let mut s = Session::default();
    for (name, x) in [("Plate", 0), ("Cover", 200)] {
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 40, "corner": [x, 0, 0], "body_name": name}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Steel"}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = solidcraft_doc::ids::encode(s.drawing("test").unwrap().sheets[0].id);
    run(&mut s, "drawing.table.add", json!({"sheet": sheet, "kind": "parts_list"}));
    let drawing = solidcraft_doc::ids::encode(s.drawing("test").unwrap().id);
    let model = |s: &mut Session, id: &str, p: Value| {
        run(s, "drawing.close", json!({}));
        run(s, id, p);
        run(s, "drawing.open", json!({"drawing": drawing}));
    };
    // The title block's material and mass; how often each word stands in the list; what the check says.
    let printed = |s: &mut Session, words: &[&str]| {
        let cells = ["material", "mass"].map(|name| inspect_cell_on(s, 0, name));
        let d = s.drawing("test").unwrap().clone();
        let scene = build(s, &d, d.sheets[0].id).unwrap().scene;
        let table = scene.groups.iter().filter(|g| g.kind == ObjectKind::PartsList).flat_map(|g| &g.items);
        let texts: Vec<&str> = table.filter_map(|item| if let Item::Text(run) = item { Some(run.text.as_str()) } else { None }).collect();
        let counts: Vec<usize> = words.iter().map(|word| texts.iter().filter(|text| *text == word).count()).collect();
        (cells, counts)
    };
    let found = |s: &mut Session| -> Vec<(String, String)> {
        let check = run(s, "drawing.check", json!({}));
        let empty = check["findings"].as_array().unwrap().iter().filter(|f| f["why"].as_str().unwrap().contains("no usable material"));
        empty.map(|f| (f["field"].as_str().unwrap().to_owned(), f["why"].as_str().unwrap().rsplit(": ").next().unwrap().to_owned())).collect()
    };
    let fields =
        |why: &str| ["component.mass", "component.material", "row.mass"].map(|field| (field.to_owned(), format!("no usable material on {why}")));
    let sorted = |mut all: Vec<(String, String)>| {
        all.sort();
        all
    };
    // 100 x 50 x 40 mm of steel is 1.57 kg, and 0.26 kg at the default density.
    assert_eq!(printed(&mut s, &["Steel", "Default", "1.57", "0.26"]), ([String::new(), String::new()], vec![1, 0, 1, 0]));
    assert_eq!(sorted(found(&mut s)), sorted(fields("Cover").to_vec()));
    // A material typed for the part prints, and it still has no mass.
    model(&mut s, "component.metadata.set", json!({"component": "Cover", "material": "Powder, grade 2"}));
    assert_eq!(printed(&mut s, &["Powder, grade 2", "0.26"]), (["Steel; Powder, grade 2".into(), String::new()], vec![1, 0]));
    model(&mut s, "component.metadata.set", json!({"component": "Cover", "material": null}));
    // One the design hasn't got: its name prints, no mass does.
    run(&mut s, "drawing.close", json!({}));
    s.doc_mut().materials.insert("Cover".into(), "Gone alloy".into());
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    assert_eq!(printed(&mut s, &["Gone alloy", "0.26"]), (["Steel; Gone alloy".into(), String::new()], vec![1, 0]));
    let why = "no usable material on Cover (its Gone alloy isn't in the design or has no density)";
    assert_eq!(sorted(found(&mut s)), [("component.mass".to_owned(), why.to_owned()), ("row.mass".to_owned(), why.to_owned())]);
    // Left out of the mass, a body without a material keeps nothing from printing.
    run(&mut s, "drawing.close", json!({}));
    s.doc_mut().materials.remove("Cover");
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    model(&mut s, "body.mass", json!({"body": "Cover", "include": false}));
    assert_eq!((printed(&mut s, &[]).0, found(&mut s)), (["Steel".into(), "1.57 kg".into()], Vec::new()));
    model(&mut s, "body.mass", json!({"body": "Cover", "include": true}));
    model(&mut s, "material.assign", json!({"bodies": ["Cover"], "material": "Brass"}));
    assert_eq!((printed(&mut s, &["Steel", "Brass"]), found(&mut s)), ((["Steel; Brass".into(), "3.27 kg".into()], vec![1, 1]), Vec::new()));
    // Of many bodies the first few are named.
    let mut s = Session::default();
    for (at, name) in ["A", "B", "C", "D", "E"].into_iter().enumerate() {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [at * 20, 0, 0], "body_name": name, "operation": "new"}));
    }
    run(&mut s, "drawing.create", json!({}));
    let check = run(&mut s, "drawing.check", json!({})).to_string();
    assert!(check.contains("component.mass has no value: no usable material on A, B, C and 2 more\""), "{check}");
}

/// Check Drawing asks a parts list only for what it shows (#22084): a mass or a material missing from a column
/// that isn't printed, a row its filter leaves out or a cell typed over is no finding, and a material typed for
/// the part leaves only its mass missing. "Default" typed for a part is its material, and prints.
#[test]
fn the_check_asks_a_parts_list_only_for_what_it_shows() {
    let mut s = Session::default();
    for (name, number, x) in [("Plate", "P-1", 0), ("Cover", "P-2", 200)] {
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 40, "corner": [x, 0, 0], "body_name": name}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.metadata.set", json!({"component": name, "part_number": number}));
    }
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Steel"}));
    run(&mut s, "drawing.create", json!({}));
    let (drawing, sheet) = (s.drawing("test").unwrap().id, s.drawing("test").unwrap().sheets[0].id);
    let on = solidcraft_doc::ids::encode(sheet);
    let list = run(&mut s, "drawing.table.add", json!({"sheet": on, "kind": "parts_list"}))["table"].clone();
    let id = solidcraft_doc::ids::decode(list.as_str().unwrap()).unwrap();
    let columns = serde_json::to_value(&s.drawing("test").unwrap().tables.by_id(id).unwrap().table.columns).unwrap();
    // The list's columns but `hidden`, which aren't printed.
    let without = |hidden: &[&str]| {
        let mut columns = columns.clone();
        for column in columns.as_array_mut().unwrap().iter_mut().filter(|column| hidden.iter().any(|name| column["name"] == *name)) {
            column["printed"] = json!(false);
        }
        columns
    };
    let found = |s: &mut Session, columns: Value, filter: Value, overrides: Value| -> Vec<String> {
        run(s, "drawing.table.edit", json!({"table": list, "set": {"columns": columns, "filter": filter, "overrides": overrides}}));
        let check = run(s, "drawing.check", json!({}));
        let fields = check["findings"].as_array().unwrap().iter().filter_map(|f| f["field"].as_str());
        fields.filter(|field| field.starts_with("row.")).map(str::to_owned).collect()
    };
    let typed = |columns: &[&str]| columns.iter().map(|column| json!({"row": "P-2", "column": column, "text": "see note"})).collect::<Value>();
    let (all, every, none) = (without(&[]), json!({}), json!([]));
    assert_eq!(found(&mut s, all.clone(), every.clone(), none.clone()), ["row.mass"]);
    assert_eq!(found(&mut s, without(&["mass"]), every.clone(), none.clone()), ["row.material"]);
    assert_eq!(found(&mut s, without(&["mass", "material"]), every.clone(), none.clone()), [""; 0]);
    assert_eq!(found(&mut s, all.clone(), json!({"text": [{"column": "name", "contains": "Plate"}]}), none.clone()), [""; 0]);
    assert_eq!(found(&mut s, all.clone(), json!({"text": [{"column": "name", "contains": "Cover"}]}), none.clone()), ["row.mass"]);
    assert_eq!(found(&mut s, all.clone(), every.clone(), typed(&["mass"])), ["row.material"]);
    assert_eq!(found(&mut s, all.clone(), every.clone(), typed(&["mass", "material"])), [""; 0]);

    let material = |s: &mut Session, material: &str| {
        run(s, "drawing.close", json!({}));
        run(s, "component.metadata.set", json!({"component": "Cover", "material": material}));
        run(s, "drawing.open", json!({"drawing": solidcraft_doc::ids::encode(drawing)}));
    };
    for name in ["Powder, grade 2", "Default"] {
        material(&mut s, name);
        assert_eq!(found(&mut s, without(&["mass"]), every.clone(), none.clone()), [""; 0], "{name} is typed for it");
        assert_eq!(found(&mut s, all.clone(), every.clone(), none.clone()), ["row.mass"], "{name} gives no mass");
        let d = s.drawing("test").unwrap().clone();
        let scene = build(&s, &d, sheet).unwrap().scene;
        let mut table = scene.groups.iter().filter(|g| g.kind == ObjectKind::PartsList).flat_map(|g| &g.items);
        assert!(table.any(|item| matches!(item, Item::Text(run) if run.text == name)), "{name} prints");
    }
}

/// A drawing saved by 0.69.0 prints "Default" and the mass at the default density, as that release did, and
/// Check Drawing finds nothing in it, until its language is set (#22084).
#[test]
fn a_drawing_saved_by_0_69_0_keeps_its_default_material_and_mass_until_its_language_is_set() {
    let (mut s, ..) = saved_by_0_69_0(|_| {});
    let source = solidcraft_doc::ids::encode(s.drawing("test").unwrap().sources[0].id);
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "documents": {"source": source, "component": 0}}));
    let [material, mass] = ["material", "mass"].map(|name| inspect_cell_on(&mut s, 0, name));
    assert!(material == "Default" && mass.ends_with(" kg"), "{material} {mass}");
    let empty = |s: &mut Session| run(s, "drawing.check", json!({})).to_string().contains("no usable material");
    assert!(!empty(&mut s));
    run(&mut s, "drawing.set", json!({"language": "en"}));
    assert_eq!(["material", "mass"].map(|name| inspect_cell_on(&mut s, 0, name)), [String::new(), String::new()]);
    assert!(empty(&mut s));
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
    assert_eq!(paper_cell_runs_on(&reopened, 1, "mass"), "12.4 g (0.0124 kg)");
    assert_eq!(inspect_cell_on(&mut reopened, 1, "material"), "PLA");
}

/// A 128-character material name never reaches past its cell: a word too wide for it is set smaller, and its
/// notes say that it is too long.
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
    assert!(said.as_array().unwrap().contains(&json!({"fit": "too_long"})), "{said}");
}

/// A value box a fifth of a millimetre wide has its value too, whole, and the notes say that it is too long;
/// the title block still builds (valid input is never refused). So has a cell with the longest text one takes.
#[test]
fn the_narrowest_box_and_the_longest_text_are_whole_and_noted() {
    let (s, _) = mass_drawing(100.0, 10.0, 10.0, None);
    let d = s.drawing("test").unwrap();
    let fonts = solidcraft_sketch::PaperFonts::new("", "en", true);
    let block = d.sheets[0].title_block.as_ref().unwrap();
    let solidcraft_geom::title_block::CellKind::Text(text) = &block.cells.iter().find(|c| c.name == "material").unwrap().kind else {
        panic!("material is a text cell");
    };
    let value_box = Aabb2 { min: Vec2::new(10.0, 10.0), max: Vec2::new(10.2, 14.0) };
    let mut notes = Vec::new();
    let (lines, _) = value_lines(text, value_box, &fonts, "WWWWW", false, false, &mut notes).unwrap();
    assert_eq!(lines.lines.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(), ["WWWWW"]);
    assert!(notes.contains(&Note::Fit(Warning::Width)) && notes.contains(&Note::Fit(Warning::TooLong)), "{notes:?}");
    // A drawing that prints as an older release saved it draws nothing there, as that release did, and says so.
    let mut as_saved = Vec::new();
    let (lines, _) = value_lines(text, value_box, &fonts, "WWWWW", false, true, &mut as_saved).unwrap();
    assert!(lines.lines.iter().all(|(t, _)| t.is_empty()), "{:?}", lines.lines);
    assert!(as_saved.contains(&Note::Fit(Warning::Width)) && as_saved.contains(&Note::Fit(Warning::Clipped)), "{as_saved:?}");
    let longest = "Wm ".repeat(MAX_TEXT_BYTES / 3);
    let (value_box, mut notes) = (Aabb2 { min: Vec2::ZERO, max: Vec2::new(3.0, 1.8) }, Vec::new());
    let (lines, at) = value_lines(text, value_box, &fonts, longest.trim(), false, false, &mut notes).unwrap();
    assert_eq!(lines.lines.iter().map(|(t, _)| t.split_whitespace().count()).sum::<usize>(), MAX_TEXT_BYTES / 3);
    assert!(widest(&lines) <= 3.0 + 1e-6 && at.y - lines.pitch * (lines.lines.len() - 1) as f64 >= -1e-6, "{} rows", lines.lines.len());
}

/// Words pasted with runs of spaces between them are as large as the same words with one, too long or not
/// (#22084): a row has one space for a run.
#[test]
fn runs_of_spaces_make_no_letters_smaller() {
    let fonts = solidcraft_sketch::PaperFonts::new("", "en", true);
    let block = solidcraft_geom::title_block::default_block();
    let CellKind::Text(text) = &block.cells.iter().find(|c| c.name == "general_tolerances").unwrap().kind else { panic!("a text cell") };
    let value_box = Aabb2 { min: Vec2::ZERO, max: Vec2::new(65.5, 5.4) };
    for words in [18, 300] {
        let set = |space: &str| {
            let mut notes = Vec::new();
            let (lines, _) = value_lines(text, value_box, &fonts, &vec!["Wm"; words].join(space), false, false, &mut notes).unwrap();
            (lines.lines, lines.pitch, notes)
        };
        let one = set(" ");
        assert_eq!(one.2.contains(&Note::Fit(Warning::TooLong)), words == 300, "{:?}", one.2);
        assert_eq!(set(&" ".repeat(10)), one, "{words} words");
    }
}

/// A Japanese or Chinese text has no spaces to break at, and still takes the second row of a box as wide as the
/// general tolerances' and two rows high, broken between characters: it isn't too long while a row stands
/// empty (#22084). A drawing that prints as it was saved breaks at spaces alone, as before. The
/// longest text there is stays whole in that wide box, and is too long.
#[test]
fn japanese_and_chinese_text_takes_the_second_row_of_its_cell() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let dirs = vec![root.join("../../assets/fonts"), root.join("../sketch/assets/fonts")];
    let block = solidcraft_geom::title_block::default_block();
    let cell = block.cells.iter().find(|c| c.name == "general_tolerances").unwrap();
    let CellKind::Text(text) = &cell.kind else { panic!("the tolerances are a text cell") };
    let value_box = Aabb2 { min: Vec2::ZERO, max: Vec2::new(65.5, 5.4) };
    for (language, value) in [
        ("ja", "指示なき寸法の普通公差は中級による。面の肌は指示なき限り算術平均粗さ六・三とする。"),
        ("zh", "未注尺寸公差按国家标准中等级执行，锐边倒钝，去除全部毛刺，表面不得有划痕、锈迹。"),
    ] {
        let fonts = solidcraft_sketch::PaperFonts::in_dirs(dirs.clone(), "", language, true);
        let mut notes = Vec::new();
        let (lines, at) = value_lines(text, value_box, &fonts, value, false, false, &mut notes).unwrap();
        let rows: Vec<&str> = lines.lines.iter().map(|(row, _)| row.as_str()).collect();
        assert_eq!((rows.len(), rows.concat().as_str()), (2, value), "{rows:?}");
        assert!(widest(&lines) <= 65.5 + 1e-6 && at.y - lines.pitch >= -1e-6, "{rows:?} from {at:?}");
        assert_eq!(notes, [Note::Fit(Warning::Width)], "{language}: smaller, and not too long");
        let (saved, _) = value_lines(text, value_box, &fonts, value, false, true, &mut Vec::new()).unwrap();
        assert_eq!(saved.lines.len(), 1, "{language}: {:?}", saved.lines);

        let (longest, mut notes) = (value.repeat(MAX_TEXT_BYTES / value.len()), Vec::new());
        let (lines, _) = value_lines(text, value_box, &fonts, &longest, false, false, &mut notes).unwrap();
        assert_eq!(lines.lines.iter().map(|(row, _)| row.as_str()).collect::<String>(), longest);
        assert!(notes.contains(&Note::Fit(Warning::TooLong)) && widest(&lines) <= 65.5 + 1e-6, "{notes:?}");
    }
}

/// The cap heights of the runs set in cell `name`'s value box, by their scale against the
/// `Title` label's, set in the same font.
fn value_caps(s: &Session, sheet: u64, name: &str) -> Vec<(TextRun, f64)> {
    let drawn = runs(s, sheet);
    let d = s.drawing("test").unwrap();
    let title = d.sheets[0].title_block.as_ref().unwrap().cells[0].label.as_ref().unwrap();
    let label = find(&drawn, &crate::paper_words::resolve(&d.language, &title.text)).scale;
    let label_mm = title.cap_mm;
    let value_box = placed(s, name).value_box;
    drawn
        .into_iter()
        .filter(|r| value_box.inflated(1e-9).contains(r.origin))
        .map(|r| {
            let cap = r.scale / label * label_mm;
            (r, cap)
        })
        .collect()
}

/// A part name too long for the ISO 7200 block's Title cell on one line at 2.5 mm (#25953) breaks between words
/// onto lines that fit the cell, in the largest letters that do, 2.5 mm or more there. Nothing is clipped; `drawing.inspect` still notes the name's length.
#[test]
fn a_long_part_name_breaks_onto_lines_no_smaller_than_2_5_mm() {
    let (mut s, sheet) = iso_7200_drawing();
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
    assert!(!said.contains(&json!({"fit": "too_long"})), "{said:?}");
}

/// A name a little too wide still shrinks on one line as before, while it stays at 2.5 mm or more
/// (#25953): a 40-character name is set about 14% smaller in the Title cell.
#[test]
fn a_name_a_little_too_wide_shrinks_on_one_line() {
    let (mut s, sheet) = iso_7200_drawing();
    let name = "Servo mount bracket, left hand, black A1";
    typed(&mut s, json!({"title": name}));
    let set = value_caps(&s, sheet, "title");
    assert_eq!(set.len(), 1, "{:?}", set.iter().map(|(r, _)| &r.text).collect::<Vec<_>>());
    let (run, cap) = &set[0];
    assert_eq!(run.text, name);
    assert!(*cap < 5.0 - 1e-9 && *cap >= 2.5, "set {cap} mm high");
    assert_eq!(notes(&mut s, "title"), json!([{"fit": "chars", "count": 40, "max": 25}, {"fit": "width"}]));
}

/// One word too wide for the Title cell even at 1.8 mm can't break between words, so it is whole in smaller
/// letters, and too long (#22084).
#[test]
fn a_word_too_wide_at_the_least_size_is_whole_and_too_long() {
    let (mut s, sheet) = iso_7200_drawing();
    let word = "W".repeat(60);
    typed(&mut s, json!({"title": word}));
    let value_box = placed(&s, "title").value_box;
    let set = value_caps(&s, sheet, "title");
    assert_eq!(set.len(), 1);
    let (run, cap) = &set[0];
    assert!(run.text == word && *cap < 1.8, "`{}` {cap} mm high", run.text);
    let end = run.glyphs.last().map_or(run.origin.x, |g| run.origin.x + g.x + g.advance);
    assert!(end <= value_box.max.x + 1e-6);
    assert_eq!(notes(&mut s, "title"), json!([{"fit": "chars", "count": 60, "max": 25}, {"fit": "width"}, {"fit": "too_long"}]));
}

/// What else doesn't fit its cell in a drawing saved by 0.69.0 prints as that release printed it (#24621, #25953):
/// a wrapped text from its box's top, rows past the cell noted; a long name broken onto lines of 2.5 mm or more, a
/// name a little too wide smaller on one; a label smaller down to 2.5 mm, and past that cut with an ellipsis.
#[test]
fn a_drawing_saved_by_0_69_0_sets_what_does_not_fit_as_it_did() {
    let long = "Rotating servo mount bracket, left hand, anodised black, for 3 mm plate";
    let (mut s, sheet, _) = saved_by_0_69_0(|design| {
        let sheet = &mut design["drawings"][0]["sheets"][0];
        sheet["title_block_overrides"]["title"] = json!(long);
        sheet["title_block_overrides"]["legal_owner"] = json!("One\nTwo\nThree\nFour");
        for cell in sheet["title_block"]["cells"].as_array_mut().unwrap() {
            if cell["name"] == "department" {
                cell["label"]["cap_mm"] = json!(3.5);
            } else if cell["name"] == "language" {
                cell["label"]["text"] = json!("Language code");
            }
        }
    });
    let drawn = runs(&s, sheet);
    let tolerances = placed(&s, "general_tolerances").value_box;
    let note = cells(&mut s).into_iter().find(|c| c["name"] == "general_tolerances").unwrap()["text"].as_str().unwrap().to_string();
    let wrapped = paper_lines(&note, None, "", 2.5, Some(tolerances.size().x), &TextStyle::default()).unwrap();
    assert!(wrapped.lines.len() > 1, "{wrapped:?}");
    for (row, (line, _)) in wrapped.lines.iter().enumerate() {
        near(find(&drawn, line).origin, Vec2::new(tolerances.min.x, tolerances.max.y - 2.5 - row as f64 * wrapped.pitch));
    }
    assert_eq!(notes(&mut s, "general_tolerances"), Value::Null);
    find(&drawn, "Four");
    assert_eq!(notes(&mut s, "legal_owner"), json!([{"fit": "height"}]));

    let set = value_caps(&s, sheet, "title");
    assert!(set.len() >= 2 && set.iter().all(|(_, cap)| *cap >= 2.5 - 1e-9), "{:?}", set.iter().map(|(r, cap)| (&r.text, cap)).collect::<Vec<_>>());
    assert_eq!(set.iter().map(|(r, _)| r.text.as_str()).collect::<Vec<_>>().join(" "), long);
    assert!(!notes(&mut s, "title").to_string().contains("clipped"));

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

    let name = "Servo mount bracket, left hand, black A1";
    let (s, sheet, _) = saved_by_0_69_0(|design| design["drawings"][0]["sheets"][0]["title_block_overrides"]["title"] = json!(name));
    let set = value_caps(&s, sheet, "title");
    assert!(
        set.len() == 1 && set[0].0.text == name && set[0].1 < 5.0 - 1e-9 && set[0].1 >= 2.5,
        "{:?}",
        set.iter().map(|(r, cap)| (&r.text, cap)).collect::<Vec<_>>()
    );
}

/// A drawing saved by 0.69.0 prints a text too long for its cell cut with an ellipsis, as that release did,
/// until its language is set (#22084); then it is whole.
#[test]
fn a_drawing_saved_by_0_69_0_cuts_a_long_text_until_its_language_is_set() {
    let word = "W".repeat(60);
    let (mut s, sheet, _) = saved_by_0_69_0(|design| design["drawings"][0]["sheets"][0]["title_block_overrides"]["title"] = json!(word));
    let title = |s: &Session| value_caps(s, sheet, "title").into_iter().map(|(r, cap)| (r.text, cap)).collect::<Vec<_>>();
    let set = title(&s);
    assert!(set.len() == 1 && set[0].0.ends_with(ELLIPSIS) && (set[0].1 - 2.5).abs() < 1e-6, "{set:?}");
    assert!(notes(&mut s, "title").to_string().contains("clipped"));
    run(&mut s, "drawing.set", json!({"language": "en"}));
    assert_eq!(title(&s).iter().map(|(text, _)| text.as_str()).collect::<Vec<_>>(), [word.as_str()]);
    assert!(!notes(&mut s, "title").to_string().contains("clipped"));
}

/// The least size a value shrinks to in a drawing that prints as saved: 2.5 mm, or the cell's own size when smaller, and never under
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
/// types over a cell, fits its cell at its own size, so `drawing.inspect` notes no fit on any cell. One is a
/// hair too wide: an assembly's tolerances are 66.2 mm long on a row of 65.2, so they are set 2.46 mm high for 2.5.
#[test]
fn every_built_in_word_fits_its_cell() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    let mut over = Vec::new();
    for template in solidcraft_doc::drawing::template::BUILT_INS {
        run(&mut s, "drawing.create", json!({"template": template}));
        for cell in cells(&mut s) {
            let fit: Vec<&Value> = cell["notes"].as_array().into_iter().flatten().filter(|note| note.get("fit").is_some()).collect();
            let assembly_note = cell["name"] == "general_tolerances" && template.ends_with("assembly") && fit == [&json!({"fit": "width"})];
            if assembly_note {
                let sheet = s.drawing("test").unwrap().sheets[0].id;
                let row = runs(&s, sheet).into_iter().find(|r| r.text.starts_with("Unless stated")).unwrap();
                assert!(row.scale * 1409.0 > 2.45, "{template}: {} mm high", row.scale * 1409.0);
            } else if !fit.is_empty() {
                over.push(format!("{template} {}: {:?} {fit:?}", cell["name"], cell["text"]));
            }
        }
        run(&mut s, "drawing.close", json!({}));
    }
    assert!(over.is_empty(), "{over:#?}");
}

/// A label too wide for its cell (#24621) is set smaller on its row, down to 1.8 mm (#22084), and past that
/// goes on two, its value under the second: whole, never past the cell; `drawing.inspect` notes each.
#[test]
fn a_label_too_wide_for_its_cell_stays_inside_it() {
    let (mut s, sheet) = drawing();
    let mut block = serde_json::to_value(solidcraft_geom::title_block::iso_7200_block()).unwrap();
    let block_cells = block["cells"].as_array_mut().unwrap();
    let mut relabel = |name: &str, text: &str, cap_mm: f64| {
        let cell = block_cells.iter_mut().find(|c| c["name"] == name).unwrap();
        cell["label"] = json!({"text": text, "cap_mm": cap_mm});
    };
    relabel("department", "Department", 3.5);
    relabel("language", "Language code", 2.5);
    relabel("revision", "Revision of the drawing", 2.5);
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block}));
    typed(&mut s, json!({"revision": "B"}));
    let drawn = runs(&s, sheet);
    for (name, rows) in [("department", vec!["Department"]), ("language", vec!["Language", "code"]), ("revision", vec!["Revision of", "the drawing"])]
    {
        let cell = placed(&s, name);
        let first = drawn.iter().position(|r| r.text == rows[0]).unwrap_or_else(|| panic!("{name}'s label is drawn"));
        let label = &drawn[first..first + rows.len()];
        // One row stands where a label does; the first of two has its capitals' top where that has.
        let at = cell.label_at.unwrap();
        assert!((label[0].origin.x - at.x).abs() < 1e-9 && label[0].origin.y >= at.y - 1e-9, "{name}");
        if rows.len() == 1 {
            near(label[0].origin, at);
            assert_eq!(notes(&mut s, name), json!([{"fit": "width"}]), "{name}");
        }
        assert_eq!(label.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), rows, "{name}");
        for row in label {
            let end = row.glyphs.last().map_or(row.origin.x, |g| row.origin.x + g.x + g.advance);
            assert!(end <= cell.value_box.max.x + 1e-6, "{name}'s label `{}` ends at {end}, past {}", row.text, cell.value_box.max.x);
        }
        assert!(notes(&mut s, name).to_string().contains("width") && !notes(&mut s, name).to_string().contains("too_long"), "{name}");
    }
    // The value stands clear under the label's second row.
    let (label, value) = (find(&drawn, "the drawing"), find(&drawn, "B"));
    let cap = value.scale * 1409.0;
    assert!(value.origin.y + cap < label.origin.y - 0.5, "B, {cap} mm high at {}, under {}", value.origin.y, label.origin.y);
}

/// Where the run `text` ends: its origin plus its width at `cap_mm`.
fn end_of(runs: &[TextRun], text: &str, cap_mm: f64) -> f64 {
    find(runs, text).origin.x + width(text, cap_mm)
}

/// In an Arabic or a Hebrew drawing the built-in block's words sit at their start, the right (#22084):
/// each label ends at its cell's right padding, and a word value ends at its value box's right side.
/// The numbers keep their side: the date of issue still starts at the left and the sheet stays
/// centred. In English, and in a drawing with no direction of its own, the words start at the left
/// as before. Only the side moves: the cells' boxes are where they were.
#[test]
fn an_arabic_or_hebrew_drawings_words_start_at_the_right_and_its_numbers_keep_their_side() {
    crate::paper_words::install_test_catalogs();
    let (mut s, sheet) = iso_7200_drawing();
    typed(&mut s, json!({"title": "Bracket", "date_of_issue": "2026-12-21", "created_by": "C. W."}));
    let boxes = |s: &Session| ["title", "date_of_issue", "sheet", "created_by"].map(|name| placed(s, name));
    let english = boxes(&s);
    for language in ["ar", "he-IL", "en", "qps-ploc"] {
        run(&mut s, "drawing.set", json!({"language": language}));
        let drawn = runs(&s, sheet);
        let [title, date, sheet_cell, created] = boxes(&s);
        assert_eq!([&title, &date, &sheet_cell, &created].map(|c| c.rect), english.each_ref().map(|c| c.rect), "{language}: the boxes stay");
        let title_text = PaperText::built_in("drawing.paper.cell.title");
        let label = crate::paper_words::resolve(language, &title_text);
        let (at, b) = (title.label_at.unwrap(), title.value_box);
        if solidcraft_geom::cell::right_to_left(language) {
            assert!((end_of(&drawn, &label, 2.5) - b.max.x).abs() < 1e-9, "{language}: the label ends at the right");
            assert!((end_of(&drawn, "Bracket", 5.0) - b.max.x).abs() < 1e-9, "{language}: the title ends at the right");
            assert!((end_of(&drawn, "C. W.", 3.5) - created.value_box.max.x).abs() < 1e-9, "{language}: a name ends at the right");
        } else {
            near(find(&drawn, &label).origin, at);
            assert!((find(&drawn, "Bracket").origin.x - b.min.x).abs() < 1e-9, "{language}: the title starts at the left");
            assert!((find(&drawn, "C. W.").origin.x - created.value_box.min.x).abs() < 1e-9, "{language}");
        }
        assert!((find(&drawn, "2026-12-21").origin.x - date.value_box.min.x).abs() < 1e-9, "{language}: the date keeps the left");
        let one = find(&drawn, "1/1");
        assert!((one.origin.x + width("1/1", 3.5) / 2.0 - sheet_cell.value_box.center().x).abs() < 1e-9, "{language}: the sheet keeps the middle");
    }
}

/// The block 0.69.0 saved, its labels with no side and its words at the left, opens as saved in an Arabic
/// drawing (#22084): every label and value where it was in English. It saves back as it was read.
#[test]
fn a_block_saved_before_starts_keeps_its_words_at_the_left_in_arabic() {
    crate::paper_words::install_test_catalogs();
    let (mut s, sheet, file) = saved_by_0_69_0(|design| design["name"] = json!("Bracket"));
    let before = runs(&s, sheet);
    run(&mut s, "drawing.set", json!({"language": "ar"}));
    let after = runs(&s, sheet);
    let language = placed(&s, "language").rect;
    let others = |runs: Vec<TextRun>| runs.into_iter().filter(|r| !language.contains(r.origin) && !of_no_material(r)).collect::<Vec<_>>();
    assert_eq!(others(after), others(before), "every run where it was");
    let saved = serde_json::to_value(s.drawing("test").unwrap().sheets[0].title_block.as_ref().unwrap()).unwrap();
    assert_eq!(saved, file["sheets"][0]["title_block"]);
}

/// A drawing's date format (#22084). A day typed in it is saved as ISO and shows in it in the title
/// block; another format shows every saved day again; text that isn't a day shows as typed. The date
/// cell carries the format's pattern, small, under the date, and prints with the block. A drawing with
/// no format of its own writes ISO.
#[test]
fn a_revisions_date_shows_in_the_drawings_format_with_its_pattern_under_it() {
    let (mut s, sheet) = drawing();
    let cell = placed(&s, "date_of_issue");
    let drawn = runs(&s, sheet);
    let hint = find(&drawn, "YYYY-MM-DD").clone();
    let label = find(&drawn, "Date of issue");
    assert!((hint.origin.x - label.origin.x).abs() < 1e-9 && hint.scale < label.scale, "under the label, no larger than it");
    assert!(hint.origin.y >= cell.value_box.min.y - HINT_DROP_MM - 1e-9 && hint.origin.y + HINT_CAP_MM < cell.value_box.max.y, "inside the cell");
    let dates = |s: &mut Session, format: &str| {
        run(s, "drawing.set", json!({"dates": format}));
    };
    dates(&mut s, "day_month_year_slash");
    let reply = run(&mut s, "drawing.revision.add", json!({"set": {"date": "21/12/2026"}}));
    assert_eq!(reply["rows"][0]["date"], "2026-12-21", "saved as ISO: {reply}");
    let drawn = runs(&s, sheet);
    find(&drawn, "21/12/2026");
    find(&drawn, "DD/MM/YYYY");
    assert!(drawn.iter().all(|r| r.text != "YYYY-MM-DD" && r.text != "2026-12-21"));
    dates(&mut s, "day_month_year_dot");
    let drawn = runs(&s, sheet);
    find(&drawn, "21.12.2026");
    find(&drawn, "DD.MM.YYYY");
    let row = reply["row"].clone();
    run(&mut s, "drawing.revision.edit", json!({"row": row, "set": {"date": "TBC"}}));
    find(&runs(&s, sheet), "TBC");
    assert!(runs(&s, sheet).iter().all(|r| r.text != "DD.MM.YYYY"), "no format stands under a text it doesn't fit");
    // So is a day in another order than the drawing's, with a warning that names the format.
    let reply = s.execute("drawing.revision.edit", &json!({"row": row, "set": {"date": "12/21/2026"}})).unwrap();
    let why = reply["warnings"].to_string();
    assert!(why.contains("12/21/2026") && why.contains("DD.MM.YYYY"), "{why}");
    find(&runs(&s, sheet), "12/21/2026");
    assert!(runs(&s, sheet).iter().all(|r| r.text != "DD.MM.YYYY"), "no format stands under it either");
    dates(&mut s, "iso");
    run(&mut s, "drawing.revision.edit", json!({"row": row, "set": {"date": "2026-12-21"}}));
    let drawn = runs(&s, sheet);
    let (date, under) = (find(&drawn, "2026-12-21"), find(&drawn, "YYYY-MM-DD"));
    assert_eq!(under.origin, hint.origin, "the format is where it was in the empty cell");
    let gap = date.origin.y - (under.origin.y + HINT_CAP_MM);
    assert!((HINT_LEAST_GAP_MM + HINT_DROP_MM - 1e-9..=HINT_GAP_MM + HINT_DROP_MM + 1e-9).contains(&gap), "{gap} mm between the two");
    assert!(date.origin.y + 2.5 <= cell.value_box.max.y + 1e-9, "the date keeps clear of its label");
    assert_eq!(notes(&mut s, "date_of_issue"), Value::Null);
    // As the computer writes dates, what a drawing saved before formats has: the date as it is saved,
    // whatever it is, in the middle of its cell with no pattern under it.
    dates(&mut s, "computer");
    for date in ["2026-12-21", "21/12/2026"] {
        run(&mut s, "drawing.revision.edit", json!({"row": row, "set": {"date": date}}));
        let drawn = runs(&s, sheet);
        find(&drawn, date);
        let patterns = DateFormat::ALL.map(DateFormat::pattern);
        assert!(drawn.iter().all(|r| !patterns.contains(&Some(r.text.as_str()))), "no format is printed");
        near(find(&drawn, date).origin, Vec2::new(cell.value_box.min.x, cell.value_box.center().y - 1.25));
    }
}

/// The date cell of the sheet's block, as `change` leaves it.
fn resized(s: &mut Session, change: impl FnOnce(&mut solidcraft_geom::title_block::Cell)) {
    s.edit_drawing("test", |d| {
        let block = std::sync::Arc::make_mut(&mut d.sheets[0]).title_block.as_mut().unwrap();
        change(block.cells.iter_mut().find(|cell| cell.name == "date_of_issue").unwrap());
        Ok(())
    })
    .unwrap();
}

/// In the built-in block every format fits under its date, 1.75 mm high, on either side.
#[test]
fn every_date_format_fits_under_its_date() {
    let (s, _) = drawing();
    let value_box = placed(&s, "date_of_issue").value_box;
    let block = s.drawing("test").unwrap().sheets[0].title_block.clone().unwrap();
    let CellKind::Text(text) = &block.cells.iter().find(|cell| cell.name == "date_of_issue").unwrap().kind else { panic!("a text cell") };
    let fonts = PaperFonts::new("", "en", true);
    for format in DateFormat::ALL {
        let ((lines, at), date_y) =
            date_hint(format, text, value_box, value_box.min, false, &fonts).unwrap_or_else(|| panic!("no room for {format:?}"));
        assert!((width(format.pattern().unwrap(), 1.75) - widest(&lines)).abs() < 1e-9 && widest(&lines) <= value_box.size().x);
        assert!(at.y >= value_box.min.y - HINT_DROP_MM - 1e-9 && date_y + text.cap_mm <= value_box.max.y + 1e-9, "{format:?}: {at:?} {date_y}");
    }
    assert!(date_hint(DateFormat::Computer, text, value_box, value_box.min, false, &fonts).is_none(), "no one format to print");
}

/// In a cell too low or too narrow for both, the format steps aside and the date is where it would be
/// without it.
#[test]
fn a_date_cell_too_small_prints_its_date_alone() {
    for rect in [[-68.0, 11.0, -40.0, 20.0], [-48.0, 10.0, -40.0, 20.0]] {
        let (mut s, sheet) = drawing();
        resized(&mut s, |cell| cell.rect_mm = rect);
        typed(&mut s, json!({"date_of_issue": "2026-12-21"}));
        let drawn = runs(&s, sheet);
        assert!(drawn.iter().all(|r| r.text != "YYYY-MM-DD"), "{rect:?}");
        let value_box = placed(&s, "date_of_issue").value_box;
        assert!(drawn.iter().any(|r| value_box.contains(r.origin)), "{rect:?}: the date is drawn");
    }
}

/// A block saved before the format was printed says nothing of it: it is read and saved the same, and
/// prints no format however tall its date cell is, so an older drawing prints as it did.
#[test]
fn a_block_saved_before_the_format_prints_without_it() {
    let block = solidcraft_geom::title_block::default_block();
    let mut saved = serde_json::to_value(&block).unwrap();
    let cells = saved["cells"].as_array_mut().unwrap();
    let date = cells.iter_mut().find(|cell| cell["name"] == "date_of_issue").unwrap();
    let text = date["kind"].as_object_mut().unwrap();
    let field = text.values_mut().find_map(|v| v.as_object_mut()).unwrap_or_else(|| panic!("a text cell"));
    assert_eq!(field.remove("date_format"), Some(json!(true)), "a new block says so");
    let old: TitleBlock = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(serde_json::to_value(&old).unwrap(), saved, "saved as it was read");
    let (mut s, sheet) = drawing();
    resized(&mut s, |cell| {
        if let CellKind::Text(text) = &mut cell.kind {
            text.date_format = false;
        }
    });
    assert!(runs(&s, sheet).iter().all(|r| r.text != "YYYY-MM-DD"));
}

/// Names of twenty letters stay whole in Created by and Approved by: set
/// a little smaller where they must be, never under the smallest lettering, and never clipped.
#[test]
fn a_twenty_letter_name_stays_whole_in_the_name_cells() {
    let (s, _) = drawing();
    let fonts = PaperFonts::new("", "en", true);
    let block = s.drawing("test").unwrap().sheets[0].title_block.clone().unwrap();
    for name in ["created_by", "approved_by"] {
        let cell = block.cells.iter().find(|cell| cell.name == name).unwrap();
        let CellKind::Text(text) = &cell.kind else { panic!("{name} is text") };
        for person in [
            "Alexandra Montgomery",
            "\u{41a}\u{43e}\u{43d}\u{441}\u{442}\u{430}\u{43d}\u{442}\u{438}\u{43d} \u{429}\u{435}\u{440}\u{431}\u{430}\u{43a}\u{43e}\u{432}\u{44b}",
        ] {
            assert_eq!(person.chars().count(), 20);
            let mut notes = Vec::new();
            let (lines, _) = value_lines(text, placed(&s, name).value_box, &fonts, person, false, false, &mut notes).unwrap();
            assert_eq!(lines.lines.len(), 1, "{person} in {name}: on one line");
            assert!(!notes.iter().any(|note| matches!(note, Note::Fit(Warning::Clipped | Warning::TooLong))), "{person} in {name}: {notes:?}");
        }
    }
}
