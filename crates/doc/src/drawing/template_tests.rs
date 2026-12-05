use std::collections::BTreeMap;

use solidcraft_geom::cell::{Content, HAlign, Part, Projection, Source as FieldSource};
use solidcraft_geom::drawing_sheet::SheetSize;
use solidcraft_geom::paper::line::LineKind;
use solidcraft_geom::title_block;
use solidcraft_kernel::api::{Seg2, Vec2};

use super::*;
use crate::drawing::Sheet;
use crate::drawing::symbol::{Piece, PlacedSymbol, Symbol};
use crate::drawing::tests::plate;

fn made(name: &str) -> Drawing {
    built_in(name).unwrap_or_else(|| panic!("no built-in {name}")).unwrap()
}

/// The built-in `name` with a block whose general tolerances are `text`: a shop's own template.
fn shop(name: &str, text: &str) -> Drawing {
    let mut d = made(name);
    let block = Arc::make_mut(&mut d.sheets[0]).title_block.as_mut().unwrap();
    let cell = block.cells.iter_mut().find(|cell| cell.name == "general_tolerances").unwrap();
    let CellKind::Text(cell) = &mut cell.kind else { panic!("the tolerances cell shows text") };
    cell.content = Content(vec![Part::Text(text.into())]);
    check(&d).unwrap();
    d
}

/// The general tolerances typed over a template's first sheet's block.
fn note(d: &Drawing) -> Option<&str> {
    d.sheets[0].title_block_overrides.get("general_tolerances").map(String::as_str)
}

/// Every built-in is a template on its ISO paper, lying flat (A4 too), with the ISO border
/// and the built-in title block, a part's with the part note typed over its general tolerances and
/// an assembly's with the assembly note, the same bytes each time it is made. Each size comes as
/// both. Another name is none.
#[test]
fn every_built_in_is_a_template_on_its_paper() {
    let mut seen = BTreeSet::new();
    assert_eq!(BUILT_INS.len(), 10);
    for &name in BUILT_INS {
        let d = made(name);
        check(&d).unwrap();
        assert_eq!(d.sheets.len(), 1, "{name}");
        let sheet = &d.sheets[0];
        let (size, kind) = name.strip_prefix("iso-").unwrap().split_once('-').unwrap();
        let want = if kind == "assembly" { ASSEMBLY_NOTE } else { PART_NOTE };
        assert_eq!((note(&d), assembly(name)), (Some(want), Some(kind == "assembly")), "{name}");
        let want = if kind == "assembly" { ASSEMBLY_TYPE } else { PART_TYPE };
        assert_eq!(d.sheets[0].title_block_overrides.get("document_type").map(String::as_str), Some(want), "{name}: its document type");
        let SheetSize::Standard(paper) = sheet.sheet.size else { panic!("{name}: a standard size") };
        assert_eq!(serde_json::to_value(paper).unwrap(), serde_json::json!(size), "{name}");
        assert_eq!((sheet.sheet.orientation, &sheet.border), (Orientation::Landscape, &Some(DrawingBorderProfile::iso())), "{name}");
        assert_eq!(sheet.title_block, Some(title_block::default_block()), "{name}: the built-in block");
        assert_eq!(d.name, format!("ISO {}", size.to_uppercase()));
        assert_eq!(title(name), Some(d.name.clone()), "{name}: its title without making it");
        assert_eq!(d.to_json().unwrap(), made(name).to_json().unwrap(), "{name}: the same bytes");
        assert!(seen.insert(d.to_json().unwrap()), "{name}: a built-in of its own");
    }
    for name in ["iso-a5-part", "iso-a3-parts", "iso-a3-assembly-x", "iso-A3-part", "iso-a3-", "a3-part", "iso-", ""] {
        assert!(built_in(name).is_none() && title(name).is_none() && assembly(name).is_none(), "{name}");
    }
}

/// A part drawing starts on A3 and an assembly drawing on A2, each with its own note. An older name
/// (`iso-a3`, before the built-ins came in two kinds) reads as that size's part template.
#[test]
fn a_part_starts_on_a3_and_an_assembly_on_a2() {
    assert_eq!((default_for(false), default_for(true)), ("iso-a3-part", "iso-a2-assembly"));
    assert!(BUILT_INS.contains(&default_for(false)) && BUILT_INS.contains(&default_for(true)));
    assert_ne!(PART_NOTE, ASSEMBLY_NOTE);
    for size in ["a4", "a3", "a2", "a1", "a0"] {
        let old = format!("iso-{size}");
        assert_eq!(made(&old).to_json().unwrap(), made(&format!("iso-{size}-part")).to_json().unwrap(), "{old}");
        assert_eq!((title(&old), assembly(&old)), (title(&format!("iso-{size}-part")), Some(false)), "{old}");
    }
    // A template saved from a built-in keeps its note, and so does a drawing made from it.
    let d = instantiate(&made("iso-a2-assembly"), "Frame drawing", &BTreeSet::new(), &mut IdSource::seeded(1)).unwrap();
    assert_eq!((note(&d), note(&from_drawing(&d).unwrap())), (Some(ASSEMBLY_NOTE), Some(ASSEMBLY_NOTE)));
}

/// A template is saved and read as a drawing is, and is still a template.
#[test]
fn a_template_reads_back_as_saved() {
    let mut d = shop("iso-a2-part", "ISO 13920-B");
    d.projection = Projection::First;
    let saved = d.to_json().unwrap();
    let read = Drawing::from_json(&saved).unwrap();
    check(&read).unwrap();
    assert_eq!(read, d);
}

/// A drawing with anything of a model is no template: one message names all it has.
#[test]
fn a_template_names_no_model() {
    let refusal = check(&plate()).unwrap_err().to_string();
    let all = "a template draws no design, and this one has a source, views, dimensions, balloons, a sheet that documents a component";
    assert_eq!(refusal, all);
    let mut d = made("iso-a3-part");
    Arc::make_mut(&mut d.revisions).add(None, 77).unwrap();
    assert_eq!(check(&d).unwrap_err().to_string(), "a template draws no design, and this one has revision rows");
    // A drawing's own rules come first.
    let mut d = made("iso-a3-part");
    d.sheets.clear();
    assert!(check(&d).unwrap_err().to_string().contains("a drawing has 1 to 1000 sheets"));
}

/// Applying a template gives each sheet the template's paper, border and block (its one sheet's to
/// both of a drawing's two), keeping the text typed over a cell the new block still has; nothing
/// changes for the same template; a drawing with a model is no template.
#[test]
fn a_template_applied_gives_each_sheet_its_format() {
    let mut d = instantiate(&made("iso-a3-part"), "Bracket drawing", &BTreeSet::new(), &mut IdSource::seeded(1)).unwrap();
    let id = d.allocate_id(&mut IdSource::seeded(2)).unwrap();
    d.sheets.push(Arc::new(Sheet { id, name: "Sheet 2".into(), ..(*d.sheets[0]).clone() }));
    for (cell, text) in [("material", "See note 3"), ("finish", "Black oxide")] {
        Arc::make_mut(&mut d.sheets[0]).title_block_overrides.insert(cell.into(), text.into());
    }
    assert_eq!(
        apply(&d, &made("iso-a3-part"), &mut IdSource::seeded(1)).unwrap(),
        (d.clone(), Vec::new(), Vec::new()),
        "the same template changes nothing"
    );
    let (applied, changed, _) = apply(&d, &shop("iso-a2-part", "ISO 13920-B"), &mut IdSource::seeded(1)).unwrap();
    let ids: Vec<u64> = d.sheets.iter().map(|s| s.id).collect();
    let restyled = |sheet| Restyled { sheet, paper: true, border: false, title_block: true, lost: Vec::new() };
    assert_eq!(changed, ids.iter().map(|id| restyled(*id)).collect::<Vec<_>>());
    let a2 = shop("iso-a2-part", "ISO 13920-B");
    for sheet in &applied.sheets {
        assert_eq!((sheet.sheet, &sheet.title_block), (a2.sheets[0].sheet, &a2.sheets[0].title_block));
    }
    assert_eq!(applied.sheets[0].title_block_overrides, d.sheets[0].title_block_overrides, "every cell is still there");
    assert_eq!((applied.id, applied.name.as_str(), &applied.sources), (d.id, "Bracket drawing", &d.sources));
    // A block without a finish cell: its typed text is lost, and said so.
    let mut renamed = made("iso-a3-part");
    let block = Arc::make_mut(&mut renamed.sheets[0]).title_block.as_mut().unwrap();
    block.cells.iter_mut().find(|cell| cell.name == "finish").unwrap().name = "surface".into();
    let (applied, changed, _) = apply(&d, &renamed, &mut IdSource::seeded(1)).unwrap();
    assert_eq!(changed[0], Restyled { sheet: ids[0], paper: false, border: false, title_block: true, lost: vec!["finish".into()] });
    let kept: Vec<&str> = applied.sheets[0].title_block_overrides.keys().map(String::as_str).collect();
    assert_eq!(kept, ["document_type", "general_tolerances", "material"], "the template's note is typed text too, and its cell is still there");
    assert!(apply(&d, &plate(), &mut IdSource::seeded(1)).unwrap_err().to_string().starts_with("a template draws no design"));
}

/// A drawing saved before the ISO 7200 cells (#20121) keeps the title block it was saved with, cell for
/// cell, and its border keeps printing no labels: reading and saving it again changes neither.
#[test]
fn a_drawing_saved_before_the_iso_7200_cells_keeps_its_block_and_prints_no_labels() {
    let mut old = made("iso-a3-part");
    let sheet = Arc::make_mut(&mut old.sheets[0]);
    let mut block = sheet.title_block.clone().unwrap();
    block.cells.retain(|cell| cell.rect_mm[1] < 49.0);
    block.size_mm.y = 49.0;
    sheet.title_block = Some(block.clone());
    sheet.title_block_overrides.remove("document_type");
    let mut value: serde_json::Value = serde_json::from_str(&old.to_json().unwrap()).unwrap();
    // The border as an older release saved it: no `zone_labels`.
    let border = value["sheets"][0]["border"].as_object_mut().unwrap();
    assert_eq!(border.remove("zone_labels"), Some(serde_json::json!(true)));
    let read = Drawing::from_json(&value.to_string()).unwrap();
    assert_eq!(read.sheets[0].title_block, Some(block), "the block it was saved with, twelve cells");
    assert_eq!(read.sheets[0].title_block.as_ref().map(|b| b.cells.len()), Some(12));
    assert_eq!(read.sheets[0].border.map(|b| b.zone_labels), Some(false));
    assert_ne!(read.sheets[0].title_block, Some(title_block::default_block()));
    assert_eq!(Drawing::from_json(&read.to_json().unwrap()).unwrap().sheets[0].title_block, read.sheets[0].title_block);
}

/// A drawing saved as a template keeps its sheets and leaves its model behind, and reads back as
/// one; a drawing's own file is no template.
#[test]
fn a_drawing_saved_as_a_template_keeps_only_its_format() {
    let mut d = plate();
    d.properties = Arc::new(serde_json::from_value(serde_json::json!({"part_number": "D-1234", "project": "Rig"})).unwrap());
    let template = from_drawing(&d).unwrap();
    check(&template).unwrap();
    assert!(template.sources.is_empty() && template.views.is_empty() && template.dimensions.is_empty() && template.balloons.is_empty());
    assert!(template.sheets.iter().all(|sheet| sheet.documents.is_none()));
    let format = |sheet: &Sheet| (sheet.id, sheet.name.clone(), sheet.sheet, sheet.border, sheet.title_block.clone(), sheet.dpi);
    assert_eq!(template.sheets.iter().map(|s| format(s)).collect::<Vec<_>>(), d.sheets.iter().map(|s| format(s)).collect::<Vec<_>>());
    assert_eq!((template.projection, &template.units), (d.projection, &d.units));
    // The drawing's number is its own; its other properties come along.
    assert_eq!((template.properties.part_number(), template.properties.project()), (None, Some("Rig")));
    assert_eq!(read(&template.to_json().unwrap()).unwrap(), template);
    // Text typed over a cell of plain text stays; over a cell that shows a field, it goes with the
    // design that field reads.
    let sheet = Arc::make_mut(&mut d.sheets[0]);
    sheet.set_title_block(Some(title_block::default_block()));
    for (cell, text) in [("general_tolerances", "ISO 2768-m"), ("material", "See note 3"), ("title", "Plate, left")] {
        sheet.title_block_overrides.insert(cell.into(), text.into());
    }
    let kept: Vec<String> = from_drawing(&d).unwrap().sheets[0].title_block_overrides.keys().cloned().collect();
    assert_eq!(kept, ["general_tolerances"]);
    let refusal = read(&d.to_json().unwrap()).unwrap_err().to_string();
    assert!(refusal.starts_with("a template draws no design"), "{refusal}");
}

/// A damaged template file, cut short or with a byte changed anywhere, is read or refused, never
/// a panic.
#[test]
fn a_damaged_template_file_never_panics() {
    let text = made("iso-a3-part").to_json().unwrap();
    let mut read_back = 0;
    for at in (0..text.len()).step_by(7) {
        let _ = text.get(..at).map(read);
        for byte in *b"\"9{-x" {
            let mut bytes = text.clone().into_bytes();
            bytes[at] = byte;
            if let Ok(changed) = String::from_utf8(bytes) {
                read_back += usize::from(read(&changed).is_ok());
            }
        }
    }
    assert!(read_back > 0, "some changes leave a template that still reads (in a name or a number)");
}

/// A drawing from a template has its own ids, none of the template's or of `taken`, the same ones
/// again from the same seed; the name it is given; and everything else of the template, the text
/// typed over its cells too.
#[test]
fn a_drawing_from_a_template_has_ids_of_its_own() {
    let mut template = made("iso-a1-part");
    let first = (*template.sheets[0]).clone();
    template.sheets.push(Arc::new(Sheet { id: 5, name: "Sheet 2".into(), ..first }));
    Arc::make_mut(&mut template.sheets[1]).title_block_overrides.insert("material".into(), "See note 3".into());
    check(&template).unwrap();
    let taken = BTreeSet::from([template.id]);
    let d = instantiate(&template, "Bracket drawing", &taken, &mut IdSource::seeded(9)).unwrap();
    let ids = |d: &Drawing| std::iter::once(d.id).chain(d.sheets.iter().map(|s| s.id)).collect::<Vec<_>>();
    assert!(ids(&d).iter().all(|id| !ids(&template).contains(id) && !taken.contains(id)), "{:?} {:?}", ids(&d), ids(&template));
    assert_eq!(ids(&d), ids(&instantiate(&template, "Bracket drawing", &taken, &mut IdSource::seeded(9)).unwrap()));
    assert_ne!(ids(&d), ids(&instantiate(&template, "Bracket drawing", &taken, &mut IdSource::seeded(10)).unwrap()));
    assert_eq!(d.name, "Bracket drawing");
    let same = |d: &Drawing| {
        let sheets: Vec<Sheet> = d.sheets.iter().map(|s| Sheet { id: 0, ..(**s).clone() }).collect();
        (sheets, d.projection, d.units.clone(), d.language.clone(), d.properties.clone())
    };
    assert_eq!(same(&d), same(&template));
    check(&d).unwrap();
    // A drawing with a model makes none.
    let refusal = instantiate(&plate(), "Copy", &taken, &mut IdSource::seeded(9)).unwrap_err().to_string();
    assert!(refusal.starts_with("a template draws no design"), "{refusal}");
}

/// Saving a reusable sheet format must not leave annotations referring to the views it removes.
#[test]
fn a_template_drops_centre_annotations_with_their_views() {
    use crate::drawing::centre_line::CentreLine;
    use crate::drawing::centre_mark::CentreMark;
    use crate::drawing::dimension::{ModelEdge, ModelPoint};

    let mut d = plate();
    let view = d.views[0].id;
    let mut ids = IdSource::seeded(9419);
    let edge = ModelEdge { body: "Part".into(), origin_feature: 1, name: "rim".into(), path: Vec::new() };
    let mark = d.allocate_id(&mut ids).unwrap();
    d.add_centre_marks([Arc::new(CentreMark { id: mark, view, edge, overshoot_mm: 2.0 })]);
    let point = |name: &str| ModelPoint {
        body: "Part".into(),
        origin_feature: 1,
        edges: vec![name.into()],
        centre: true,
        end_of_first: None,
        path: Vec::new(),
    };
    let line = d.allocate_id(&mut ids).unwrap();
    d.add_centre_lines([Arc::new(CentreLine { id: line, view, a: point("a"), b: point("b"), overshoot_mm: 2.0 })]);
    d.validate().unwrap();
    let refusal = check(&d).unwrap_err().to_string();
    assert!(refusal.contains("centre marks") && refusal.contains("centre lines"), "{refusal}");
    let template = from_drawing(&d).unwrap();
    let reopened = read(&template.to_json().unwrap()).unwrap();
    let created = instantiate(&reopened, "New part", &BTreeSet::new(), &mut IdSource::seeded(9421)).unwrap();
    for drawing in [&template, &reopened, &created] {
        assert!(drawing.views.is_empty() && drawing.centre_marks.is_empty() && drawing.centre_lines.is_empty());
        check(drawing).unwrap();
    }
    assert_eq!((d.centre_marks.len(), d.centre_lines.len()), (1, 1), "the source drawing is unchanged");
}

// Symbols in templates (#13063).

/// A company mark: a square, and the revision each placement gives.
fn mark(id: u64) -> Symbol {
    let rev = Content(vec![Part::Text("Rev ".into()), Part::Field { source: FieldSource::Prompt, key: "rev".into(), format: Default::default() }]);
    let corners = [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0], [-5.0, -5.0]];
    let path = corners.windows(2).map(|w| Seg2::Line { a: Vec2::new(w[0][0], w[0][1]), b: Vec2::new(w[1][0], w[1][1]) }).collect();
    let pieces = vec![
        Piece::Stroke { path, closed: true, line: LineKind::Visible },
        Piece::Text { at: [-4.0, -8.0], content: rev, cap_mm: None, align: HAlign::Left },
    ];
    Symbol { id, name: "Mark".into(), pieces }
}

/// `Mark` placed on `anchor` in `d`, answering `rev` with `answer` when there is one: the placement's id.
fn place(d: &mut Drawing, symbol: u64, anchor: Anchor, answer: Option<&str>, id_source: &mut IdSource) -> u64 {
    let id = d.allocate_id(id_source).unwrap();
    let answers = answer.map(|a| BTreeMap::from([("rev".to_string(), a.to_string())])).unwrap_or_default();
    d.placed_symbols.add([Arc::new(PlacedSymbol { id, symbol, anchor, at: [380.0, 20.0], scale: 1.0, angle: 0.0, answers })]);
    id
}

/// A drawing saved as a template keeps its symbols and the placement on its sheet, with its answer;
/// the placement on a view goes with the view.
#[test]
fn a_template_keeps_its_symbols_and_the_ones_on_its_sheets() {
    let mut d = plate();
    let mut id_source = IdSource::seeded(13063);
    let (sheet, view) = (d.views[0].sheet, d.views[0].id);
    let symbol = d.allocate_id(&mut id_source).unwrap();
    d.symbols.add([Arc::new(mark(symbol))]);
    let on_sheet = place(&mut d, symbol, Anchor::Sheet(sheet), Some("C"), &mut id_source);
    place(&mut d, symbol, Anchor::View(view), None, &mut id_source);
    d.validate().unwrap();
    let template = from_drawing(&d).unwrap();
    assert_eq!(template.symbols, d.symbols, "every definition stays");
    assert_eq!(template.placed_symbols.iter().map(|p| p.id).collect::<Vec<_>>(), [on_sheet], "only the sheet's placement stays");
    check(&template).unwrap();
}

/// Every drawing made from a template with a symbol placed on its sheet has both, with ids of their
/// own (none of the template's), the placement naming the new symbol and the new sheet, its answer kept.
#[test]
fn a_template_gives_its_symbols_to_every_new_drawing() {
    let mut template = made("iso-a3-part");
    let mut id_source = IdSource::seeded(13064);
    let symbol = template.allocate_id(&mut id_source).unwrap();
    template.symbols.add([Arc::new(mark(symbol))]);
    place(&mut template, symbol, Anchor::Sheet(template.sheets[0].id), Some("C"), &mut id_source);
    check(&template).unwrap();
    let template = read(&template.to_json().unwrap()).unwrap();
    let taken = BTreeSet::from([template.id]);
    let first = instantiate(&template, "First", &taken, &mut IdSource::seeded(1)).unwrap();
    let second = instantiate(&template, "Second", &taken, &mut IdSource::seeded(2)).unwrap();
    for drawn in [&first, &second] {
        check(drawn).unwrap();
        let (sheet, made_mark) = (drawn.sheets[0].id, drawn.symbols[0].id);
        assert_eq!(Symbol { id: symbol, ..(*drawn.symbols[0]).clone() }, mark(symbol), "{}: the same mark", drawn.name);
        let placed = &drawn.placed_symbols[0];
        let answers = BTreeMap::from([("rev".to_string(), "C".to_string())]);
        assert_eq!((drawn.placed_symbols.len(), placed.symbol, &placed.anchor, &placed.answers), (1, made_mark, &Anchor::Sheet(sheet), &answers));
        assert!([made_mark, placed.id].iter().all(|id| !template.object_ids().any(|old| old == *id)), "{}: ids of its own", drawn.name);
    }
    assert_ne!((first.symbols[0].id, first.placed_symbols[0].id), (second.symbols[0].id, second.placed_symbols[0].id));
}

/// Applying a template brings its symbols in: a name the drawing hasn't got comes with an id of its
/// own; one it has is replaced where it stands, so its placements show the template's mark, and an
/// answer to a prompt the new mark doesn't ask for is dropped and said so. The same marks again change
/// nothing, and no placement comes with them.
#[test]
fn a_template_applied_brings_its_symbols() {
    let mut d = made("iso-a3-part");
    let mut id_source = IdSource::seeded(13065);
    let symbol = d.allocate_id(&mut id_source).unwrap();
    d.symbols.add([Arc::new(mark(symbol))]);
    let on_sheet = place(&mut d, symbol, Anchor::Sheet(d.sheets[0].id), Some("C"), &mut id_source);
    // The company's template: a new mark with no revision, a logo, and the mark placed on its sheet.
    let mut template = made("iso-a3-part");
    let new_mark = Symbol { pieces: mark(0).pieces[..1].to_vec(), ..mark(77) };
    let logo = Symbol { name: "Logo".into(), ..mark(78) };
    template.symbols.add([Arc::new(new_mark.clone()), Arc::new(logo.clone())]);
    let anchor = Anchor::Sheet(template.sheets[0].id);
    template.placed_symbols.add([Arc::new(PlacedSymbol {
        id: 79,
        symbol: 77,
        anchor,
        at: [10.0, 10.0],
        scale: 1.0,
        angle: 0.0,
        answers: BTreeMap::new(),
    })]);
    check(&template).unwrap();
    let (applied, _, brought) = apply(&d, &template, &mut IdSource::seeded(5)).unwrap();
    let logo_id = applied.symbols.iter().find(|s| s.name == "Logo").unwrap().id;
    let mark_brought = Brought { symbol, name: "Mark".into(), replaced: true, lost: vec!["rev".into()] };
    assert_eq!(brought, [mark_brought, Brought { symbol: logo_id, name: "Logo".into(), replaced: false, lost: Vec::new() }]);
    assert_eq!(applied.symbols.by_id(symbol).unwrap().pieces, new_mark.pieces, "replaced where it stands");
    assert!(!d.object_ids().any(|id| id == logo_id), "an id of its own");
    assert_eq!(applied.placed_symbols.iter().map(|p| p.id).collect::<Vec<_>>(), [on_sheet], "none comes");
    assert!(applied.placed_symbols.by_id(on_sheet).unwrap().answers.is_empty(), "the answer to `rev` is dropped");
    let (again, changed, brought) = apply(&applied, &template, &mut IdSource::seeded(6)).unwrap();
    assert_eq!((&again, changed, brought), (&applied, Vec::new(), Vec::new()), "the same marks change nothing");
}
