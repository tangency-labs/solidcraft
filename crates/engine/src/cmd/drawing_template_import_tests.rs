use serde_json::json;
use solidcraft_geom::prelude::*;

use super::*;
use crate::schema::tests::conforms;
use crate::tests::Folder;

/// A sheet format another program could write: an A4 landscape page in millimetres, a frame 10 mm
/// in, a title block's lines, a hole mark, a company name, a title FreeCAD marks editable and a
/// number marked with `data-field`. Written by hand from the SVG specification.
const A4_FORMAT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:freecad="https://www.freecad.org/wiki/index.php?title=Svg_Namespace"
     width="297mm" height="210mm" viewBox="0 0 297 210">
  <rect x="10" y="10" width="277" height="190" fill="none" stroke="black"/>
  <line x1="187" y1="170" x2="287" y2="170" stroke="black"/>
  <line x1="187" y1="170" x2="187" y2="200" stroke="black"/>
  <circle cx="20" cy="20" r="3"/>
  <text x="190" y="178" font-size="5">ACME LTD</text>
  <text x="190" y="188" font-size="5" freecad:editable="title"><tspan>Bracket</tspan></text>
  <text x="240" y="196" font-size="3.5" data-field="drawing_number">D-0001</text>
</svg>"#;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    s.execute(IMPORT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"))
}

/// An SVG sheet format becomes a template: an A4 landscape sheet with no border or block of its own.
/// Its line work is one fixed sketch and its texts notes, all the sheet's format. A drawing made from
/// the file has them, read-only, its fields filling in; one restyled by it takes them, once, and keeps
/// what people drew and wrote.
#[test]
fn an_svg_sheet_format_becomes_a_template() {
    let folder = Folder::new("drawing-template-import");
    let (file, path) = (folder.path("acme-a4.svg"), folder.path("acme-a4.scdwg"));
    let with_job = A4_FORMAT.replace("</svg>", "<text x=\"20\" y=\"196\" font-size=\"5\" data-field=\"Project\">J-17</text>\n<text x=\"20\" y=\"186\" font-size=\"5\" data-field=\"Customer\">ANY</text>\n<text x=\"20\" y=\"100\" font-size=\"5\" transform=\"rotate(-90 20 100)\">UP</text></svg>");
    std::fs::write(&file, with_job).unwrap();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10}));
    let dry = run(&mut s, IMPORT, json!({"file": file, "dry_run": true}));
    assert!(dry.get("path").is_none() && !std::path::Path::new(&path).exists(), "a dry run writes nothing: {dry}");
    let reply = run(&mut s, IMPORT, json!({"file": file, "path": path}));
    let schema = output_schema_for::<ImportResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    assert_eq!(reply["sheet"], json!({"size_mm": [297.0, 210.0], "standard": "a4", "orientation": "landscape"}));
    assert_eq!((reply["curves"].as_u64(), reply["texts"].as_u64()), (Some(7), Some(5)), "4 frame sides, 2 lines, 1 circle: {reply}");
    assert_eq!(
        reply["fields"],
        json!([
            {"name": "title", "text": "Bracket", "cell": "title"},
            {"name": "drawing_number", "text": "D-0001", "cell": "identification_number"},
            {"name": "Project", "text": "J-17", "property": "project"},
            {"name": "Customer", "text": "ANY"},
        ])
    );
    assert_eq!(reply["skipped"], json!([{"kind": "turned text", "count": 1}]));
    assert!(reply.get("renamed_from").is_none() && std::fs::read(&path).unwrap().starts_with(b"PK"), "one .scdwg container: {reply}");
    // A .json name, as templates had, gets the .scdwg file beside it (#19918), as drawing.template.save does.
    let old = folder.path("acme-old.json");
    let beside = run(&mut s, IMPORT, json!({"file": file, "path": old}));
    assert_eq!((beside["path"].as_str(), beside["renamed_from"].as_str()), (Some(folder.path("acme-old.scdwg").as_str()), Some(old.as_str())));
    assert!(!std::path::Path::new(&old).exists(), "nothing at the .json name");
    // A drawing from the file: the page's top-left frame corner is 10 mm in from the sheet's top left.
    run(&mut s, "drawing.create", json!({"template": path}));
    let d = s.drawing("test").unwrap().clone();
    let sheet = &d.sheets[0];
    assert!(sheet.border.is_none() && sheet.title_block.is_none());
    let [sketch] = &d.sketches[..] else { panic!("one sketch: {:?}", d.sketches) };
    assert!(sketch.format && sketch.owner == Owner::Sheet(sheet.id));
    assert!(sketch.sketch.points.iter().all(|p| p.fixed) && sketch.sketch.curves.iter().all(|c| c.fixed));
    assert!(sketch.sketch.points.iter().any(|p| (p.pos - Vec2::new(10.0, 200.0)).len() < 1e-9));
    assert!(d.notes.iter().all(|n| n.format && n.anchor == Anchor::Sheet(sheet.id)));
    let name = d.notes.iter().find(|n| n.content.0 == [Part::Text("ACME LTD".into())]).unwrap();
    // Its baseline is 178 mm down a 210 mm page: 32 mm up, and its middle half its height above that.
    let half = name.cap_mm.unwrap() / 2.0;
    assert!((name.at[0] - 190.0).abs() < 1e-9 && (name.at[1] - 32.0 - half).abs() < 1e-9, "{name:?}");
    // A drawing property fills in where the text stands, and follows a change.
    let reads = |key: &str| d.notes.iter().find(|n| matches!(&n.content.0[..], [Part::Field { key: k, .. }] if k == key)).unwrap().id;
    let job = solidcraft_doc::ids::encode(reads("properties.project"));
    assert_eq!(run(&mut s, "drawing.note.inspect", json!({"note": job}))["text"], "J-17");
    run(&mut s, "drawing.properties.set", json!({"key": "project", "value": "J-18"}));
    assert_eq!(run(&mut s, "drawing.note.inspect", json!({"note": job}))["text"], "J-18");
    run(&mut s, "drawing.properties.set", json!({"key": "part_number", "value": "D-2"}));
    let number = solidcraft_doc::ids::encode(reads("number"));
    assert_eq!(run(&mut s, "drawing.note.inspect", json!({"note": number}))["text"], "D-2");
    // The format is read-only.
    for (id, p) in [
        ("drawing.sketch.edit", json!({"sketch": solidcraft_doc::ids::encode(sketch.id)})),
        ("drawing.note.edit", json!({"note": job, "set": {"at": [1, 1]}})),
        ("drawing.note.delete", json!({"note": job})),
    ] {
        let why = s.execute(id, &p).unwrap_err().to_string();
        assert!(why.contains("part of its sheet's format"), "{id}: {why}");
    }
    // A move on the sheet, as the window's drag runs, leaves it too, and says why (#34775).
    let moved = run(&mut s, "drawing.object.move", json!({"objects": [job], "by_mm": [30, -20]}));
    assert_eq!(moved["moved"], json!([]), "{moved}");
    assert_eq!(moved["not_moved"][0]["object"], job, "{moved}");
    assert!(moved["not_moved"][0]["why"].as_str().is_some_and(|why| why.contains("part of its sheet's format")), "{moved}");
    let at = |d: &drawing::Drawing| d.notes.by_id(reads("properties.project")).map(|n| n.at);
    assert_eq!(at(s.drawing("test").unwrap()), at(&d), "it stays where its template put it");
    // Its sheet exports with the format drawn.
    let svg = run(&mut s, "drawing.export", json!({"sheet": "Sheet 1"}));
    assert!(svg["svg"].as_str().is_some_and(|t| t.contains("<path")), "{svg}");
    // A drawing on the built-in template, restyled by the file, takes its format once, beside its own note.
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "drawing.create", json!({"name": "Second"}));
    run(&mut s, "drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [50, 50], "content": [{"text": "MINE"}]}));
    let applied = run(&mut s, "drawing.template.apply", json!({"template": path}));
    assert_eq!(applied["changed"][0]["format"], true, "{applied}");
    let second = s.drawing("test").unwrap().clone();
    assert_eq!((second.sketches.len(), &second.sketches[0].sketch), (1, &sketch.sketch));
    assert_eq!((second.notes.iter().filter(|n| n.format).count(), second.notes.iter().filter(|n| !n.format).count()), (5, 1));
    assert_eq!(second.properties.text("project"), Some("J-17"), "the property its note reads comes along");
    assert_eq!(run(&mut s, "drawing.template.apply", json!({"template": path}))["changed"], json!([]), "the same format changes nothing");
    run(&mut s, "drawing.template.apply", json!({"template": "iso-a3-part"}));
    let back = s.drawing("test").unwrap();
    assert!(back.sketches.is_empty() && back.notes.iter().count() == 1 && back.notes.iter().all(|n| !n.format), "only the format goes");
}

/// A field's name finds the built-in cell it stands for however it is written; a cell that reads no
/// field, and any other name, is no cell: a drawing's own text properties are read by name.
#[test]
fn a_field_finds_its_cell_by_name() {
    let cell = |name: &str| cell_named(name).map(|(cell, _)| cell);
    assert_eq!(cell("DWG NO").as_deref(), Some("identification_number"));
    assert_eq!(cell("File Name").as_deref(), Some("reference"));
    assert_eq!(cell("Scale").as_deref(), Some("scale"));
    assert_eq!((cell("general_tolerances"), cell("projection"), cell("customer")), (None, None, None));
    assert_eq!((property_named("Project"), property_named("customer")), (Some("project"), None));
    assert_eq!((field_key("Job No."), field_key("--")), ("job_no".to_string(), "field".to_string()));
}

/// A page that isn't a standard size keeps its own, lying as it does.
#[test]
fn a_page_of_its_own_size_is_kept() {
    let (sheet, standard) = paper(Vec2::new(200.0, 300.0));
    assert_eq!((sheet, standard), (Sheet { size: SheetSize::Custom { sides_mm: [200.0, 300.0] }, orientation: Orientation::Portrait }, None));
    let (sheet, standard) = paper(Vec2::new(431.0, 279.0));
    assert_eq!((sheet.size, standard.as_deref()), (SheetSize::Standard(PaperSize::AnsiB), Some("ansi_b")), "within 2 mm of ANSI B");
}

/// What isn't an SVG, has no page or writes nowhere is refused, naming why; a broken file is too.
#[test]
fn a_bad_import_is_refused() {
    let folder = Folder::new("drawing-template-import-bad");
    let mut s = Session::default();
    assert!(refused(&mut s, json!({"file": "format.dxf", "path": "x.json"})).contains(".svg file"));
    let file = folder.path("no-page.svg");
    std::fs::write(&file, r#"<svg xmlns="http://www.w3.org/2000/svg"><line x1="0" y1="0" x2="1" y2="1"/></svg>"#).unwrap();
    assert!(refused(&mut s, json!({"file": file, "path": folder.path("t.json")})).contains("no width and height"));
    let good = folder.path("good.svg");
    std::fs::write(&good, A4_FORMAT).unwrap();
    assert!(refused(&mut s, json!({"file": good})).contains("`path`"));
    assert!(refused(&mut s, json!({"file": good, "path": folder.path("t.txt")})).contains(".scdwg"));
    let broken = folder.path("broken.svg");
    std::fs::write(&broken, r#"<svg xmlns="http://www.w3.org/2000/svg" width="1e400mm" height="10mm"><line x1="0" y1="0" x2="1" y2="1"/></svg>"#)
        .unwrap();
    refused(&mut s, json!({"file": broken, "path": folder.path("t.json")}));
}

/// A blank field that fills in from the drawing is kept, a text over 4096 bytes is skipped whole and
/// a text's characters after its first run are listed as skipped, never lost unsaid. Applying the
/// template again brings back a property its notes read that the drawing lost.
#[test]
fn a_templates_blanks_long_texts_and_lost_properties() {
    let folder = Folder::new("drawing-template-import-blanks");
    let (file, path) = (folder.path("blanks.svg"), folder.path("blanks.scdwg"));
    let extra = format!(
        r#"<text x="20" y="196" font-size="5" data-field="project">J-17</text><text x="60" y="196" font-size="5" data-field="date"/><text x="20" y="150" font-size="5">{}</text><text x="20" y="120" font-size="5">ACME <tspan>LTD</tspan></text></svg>"#,
        "W".repeat(5000)
    );
    std::fs::write(&file, A4_FORMAT.replace("</svg>", &extra)).unwrap();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10}));
    let reply = run(&mut s, IMPORT, json!({"file": file, "path": path}));
    let fields = reply["fields"].as_array().unwrap();
    assert!(fields.contains(&json!({"name": "date", "text": "", "cell": "date_of_issue"})), "{reply}");
    let skipped = reply["skipped"].as_array().unwrap();
    for kind in ["text over 4096 bytes", "text after its first run"] {
        assert!(skipped.contains(&json!({"kind": kind, "count": 1})), "{kind}: {reply}");
    }
    run(&mut s, "drawing.create", json!({"template": path}));
    assert_eq!(s.drawing("test").unwrap().properties.text("project"), Some("J-17"));
    run(&mut s, "drawing.properties.set", json!({"key": "project", "value": ""}));
    assert_eq!(s.drawing("test").unwrap().properties.text("project"), None);
    let applied = run(&mut s, "drawing.template.apply", json!({"template": path}));
    assert_eq!(applied["changed"], json!([]), "{applied}");
    assert_eq!(s.drawing("test").unwrap().properties.text("project"), Some("J-17"), "the lost property comes back");
}
