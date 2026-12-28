use solidcraft_geom::cell::{Content, Projection};
use solidcraft_geom::drawing_sheet::SheetSize;
use solidcraft_geom::title_block;

use super::*;
use crate::drawing::Sheet;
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

/// The general tolerances given over a template's first sheet's block.
fn note(d: &Drawing) -> Option<&PaperText> {
    d.sheets[0].title_block_overrides.get("general_tolerances")
}

/// Every built-in is a template on its ISO paper, lying flat (A4 too), with the ISO border and the
/// built-in title block, a part's with the part note over its general tolerances and an assembly's
/// with the assembly note, the same bytes each time it is made. Each size comes as both. The notes
/// and document types are built-in messages (#19884), so they print in the drawing's language. Another
/// name is none.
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
        let want = PaperText::built_in(if kind == "assembly" { ASSEMBLY_NOTE } else { PART_NOTE });
        assert_eq!((note(&d), assembly(name)), (Some(&want), Some(kind == "assembly")), "{name}");
        let want = PaperText::built_in(if kind == "assembly" { ASSEMBLY_TYPE } else { PART_TYPE });
        assert_eq!(d.sheets[0].title_block_overrides.get("document_type"), Some(&want), "{name}: its document type");
        // Saved as its English, which the last release reads, with the message beside the record.
        let saved: serde_json::Value = serde_json::from_str(&d.to_json().unwrap()).unwrap();
        let english = crate::drawing::words::english(want.message().unwrap()).unwrap();
        assert_eq!(saved["sheets"][0]["title_block_overrides"]["document_type"], english, "{name}");
        assert_eq!(Drawing::from_json(&d.to_json().unwrap()).unwrap(), d, "{name}: read back as its message");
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
    let built_in = PaperText::built_in(ASSEMBLY_NOTE);
    assert_eq!((note(&d), note(&from_drawing(&d).unwrap())), (Some(&built_in), Some(&built_in)));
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
        Arc::make_mut(&mut d.sheets[0]).title_block_overrides.insert(cell.into(), PaperText::typed(text));
    }
    assert_eq!(apply(&d, &made("iso-a3-part"), &mut IdSource::seeded(1)).unwrap(), (d.clone(), Vec::new()), "the same template changes nothing");
    let (applied, changed) = apply(&d, &shop("iso-a2-part", "ISO 13920-B"), &mut IdSource::seeded(1)).unwrap();
    let ids: Vec<u64> = d.sheets.iter().map(|s| s.id).collect();
    let restyled = |sheet| Restyled { sheet, paper: true, border: false, title_block: true, format: false, lost: Vec::new() };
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
    let (applied, changed) = apply(&d, &renamed, &mut IdSource::seeded(1)).unwrap();
    assert_eq!(changed[0], Restyled { sheet: ids[0], paper: false, border: false, title_block: true, format: false, lost: vec!["finish".into()] });
    let kept: Vec<&str> = applied.sheets[0].title_block_overrides.keys().map(String::as_str).collect();
    assert_eq!(kept, ["document_type", "general_tolerances", "material"], "the template's built-in note stays too: its cell is still there");
    assert!(apply(&d, &plate(), &mut IdSource::seeded(1)).unwrap_err().to_string().starts_with("a template draws no design"));
}

/// A sheet's format is only on a sheet, and a template's takes the place of only the one before it:
/// a sketch people drew stays, with its id, and the format has ids of its own.
#[test]
fn a_template_applied_replaces_only_its_sheets_format() {
    let sketch = |id, sheet, name: &str, format| {
        Arc::new(SheetSketch { id, owner: Owner::Sheet(sheet), name: name.into(), sketch: solidcraft_sketch::Sketch::new(), format })
    };
    let mut template = made("iso-a3-part");
    template.sketches.push(sketch(77, template.sheets[0].id, "New frame", true));
    let mut d = instantiate(&made("iso-a3-part"), "Bracket drawing", &BTreeSet::new(), &mut IdSource::seeded(1)).unwrap();
    let on = d.sheets[0].id;
    d.sketches.extend([sketch(78, on, "Old frame", true), sketch(79, on, "Mine", false)]);
    let (applied, changed) = apply(&d, &template, &mut IdSource::seeded(3)).unwrap();
    assert_eq!(changed, [Restyled { sheet: on, paper: false, border: false, title_block: false, format: true, lost: Vec::new() }]);
    let mut names: Vec<(&str, bool)> = applied.sketches.iter().map(|s| (s.name.as_str(), s.format)).collect();
    names.sort_unstable();
    assert_eq!(names, [("Mine", false), ("New frame", true)]);
    assert!(applied.sheet_sketch(79).is_some() && applied.sheet_sketch(77).is_none() && applied.sheet_sketch(78).is_none());
    assert_eq!(apply(&applied, &template, &mut IdSource::seeded(4)).unwrap().1, [], "the same format changes nothing");
    let json = applied.to_json().unwrap();
    assert_eq!(Drawing::from_json(&json).unwrap().sketches, applied.sketches, "the marker is saved");
}

/// A property a template's format notes read comes back when the drawing has lost it, though the
/// format is the same and no sheet changes; a value of the drawing's own is kept.
#[test]
fn a_lost_property_a_formats_note_reads_comes_back() {
    let mut chosen = made("iso-a3-part");
    let on = chosen.sheets[0].id;
    let field = Part::Field { source: Source::Drawing, key: "properties.project".into(), format: Default::default() };
    let note = Note {
        id: 9001,
        anchor: Anchor::Sheet(on),
        at: [20.0, 20.0],
        content: Content(vec![field]),
        cap_mm: Some(5.0),
        wrap_mm: None,
        align: None,
        branches: Vec::new(),
        hardware: None,
        format: true,
    };
    chosen.notes.add([Arc::new(note)]);
    Arc::make_mut(&mut chosen.properties).set(crate::metadata::Owner::Design, "project", serde_json::json!("J-17")).unwrap();
    check(&chosen).unwrap();
    let d = instantiate(&made("iso-a3-part"), "Bracket drawing", &BTreeSet::new(), &mut IdSource::seeded(1)).unwrap();
    let (mut applied, changed) = apply(&d, &chosen, &mut IdSource::seeded(2)).unwrap();
    assert!(changed[0].format, "{changed:?}");
    assert_eq!(applied.properties.text("project"), Some("J-17"));
    Arc::make_mut(&mut applied.properties).set(crate::metadata::Owner::Design, "project", serde_json::json!("J-18")).unwrap();
    let (own, changed) = apply(&applied, &chosen, &mut IdSource::seeded(3)).unwrap();
    assert_eq!((changed.len(), own.properties.text("project")), (0, Some("J-18")));
    Arc::make_mut(&mut applied.properties).remove("project");
    let (back, changed) = apply(&applied, &chosen, &mut IdSource::seeded(3)).unwrap();
    assert_eq!((changed.len(), back.properties.text("project")), (0, Some("J-17")));
}

/// A drawing saved before the ISO 7200 cells (#20121) keeps the title block it was saved with, cell for
/// cell, and its border keeps printing no labels: reading and saving it again changes neither.
#[test]
fn a_drawing_saved_before_the_iso_7200_cells_keeps_its_block_and_prints_no_labels() {
    let mut old = made("iso-a3-part");
    let sheet = Arc::make_mut(&mut old.sheets[0]);
    let mut block = title_block::compact_block();
    // Its labels as an older release saved them: plain text.
    for label in block.cells.iter_mut().filter_map(|cell| cell.label.as_mut()) {
        label.text = PaperText::typed("As saved");
    }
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
        sheet.title_block_overrides.insert(cell.into(), PaperText::typed(text));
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
    Arc::make_mut(&mut template.sheets[1]).title_block_overrides.insert("material".into(), PaperText::typed("See note 3"));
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

#[test]
fn a_drawing_from_a_template_with_an_unread_profile_saves_and_reopens() {
    let mut profile = serde_json::to_value(crate::drafting_profile::DraftingProfile::default()).unwrap();
    profile["future_count_position"] = serde_json::json!("after");
    let mut more_pending = DRAWING.pending_names();
    more_pending.push("future-profile-position".into());

    for (version, pending) in [(DRAWING.current() + 1, DRAWING.pending_names()), (DRAWING.current(), more_pending)] {
        let mut record: serde_json::Value = serde_json::from_str(&made("iso-a1-part").to_json().unwrap()).unwrap();
        record["format"] = serde_json::json!(DRAWING.format_string(version));
        record["format_pending"] = serde_json::json!(pending);
        record["drafting_profile"] = profile.clone();
        let template = read(&record.to_string()).unwrap();
        assert!(template.readable_drafting_profile().is_err());

        let drawing = instantiate(&template, "Bracket drawing", &BTreeSet::new(), &mut IdSource::seeded(9)).unwrap();
        let saved = drawing.to_json().unwrap();
        let reopened = Drawing::from_json(&saved).unwrap();
        assert!(reopened.readable_drafting_profile().is_err());
        assert_eq!(reopened.format, template.format);
        assert_eq!(reopened.format_pending, template.format_pending);
        assert_eq!(reopened.name, "Bracket drawing");
        assert_ne!(reopened.id, template.id);
        assert_ne!(reopened.sheets[0].id, template.sheets[0].id);
        let saved_record: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(saved_record["drafting_profile"], profile);
    }
}

/// Saving a reusable sheet format must not leave annotations referring to the views it removes.
#[test]
fn a_template_drops_centre_annotations_with_their_views() {
    use crate::drawing::centre_line::CentreLine;
    use crate::drawing::centre_mark::CentreMark;
    use crate::drawing::dimension::{BodyPoint, ModelEdge, ModelPoint};

    let mut d = plate();
    let view = d.views[0].id;
    let mut ids = IdSource::seeded(9419);
    let edge = ModelEdge { body: "Part".into(), origin_feature: 1, name: "rim".into(), path: Vec::new() };
    let mark = d.allocate_id(&mut ids).unwrap();
    d.add_centre_marks([Arc::new(CentreMark { id: mark, view, edge, overshoot_mm: 2.0, end_overshoot_mm: None, along: None })]);
    let point = |name: &str| {
        ModelPoint::Body(BodyPoint {
            body: "Part".into(),
            origin_feature: 1,
            edges: vec![name.into()],
            centre: true,
            end_of_first: None,
            extreme: None,
            extreme_along: None,
            path: Vec::new(),
        })
    };
    let line = d.allocate_id(&mut ids).unwrap();
    d.add_centre_lines([Arc::new(CentreLine {
        id: line,
        view,
        runs: crate::drawing::centre_line::LineEnds::Points { a: point("a"), b: point("b") },
        overshoot_mm: 2.0,
        end_overshoot_mm: None,
    })]);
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

/// A template keeps nothing that sits in a view: GD&T frames and datum features go with their views
/// (#26613), as a symbol placed in one does. A symbol placed on a sheet stays, and a drawing made from
/// the template gets its own copy of it, naming that drawing's symbol and sheet.
#[test]
fn a_template_drops_gdt_and_symbols_with_their_views() {
    use crate::drawing::dimension::ModelEdge;
    use crate::drawing::gdt::{Controls, DatumFeature, FeatureFrame};
    use crate::drawing::symbol::{Piece, PlacedSymbol, Symbol};
    use cad_values::{Seg2, Vec2};
    use solidcraft_geom::gdt::{Characteristic, DatumReference, Zone, ZoneShape};
    use solidcraft_geom::paper::line::LineKind;

    let mut d = plate();
    let (view, sheet) = (d.views[0].id, d.sheets[0].id);
    let mut ids = IdSource::seeded(26613);
    let edge = || Controls::Edge { edge: ModelEdge { body: "Plate".into(), origin_feature: 1, name: "top".into(), path: Vec::new() }, along: None };
    let datum = d.allocate_id(&mut ids).unwrap();
    d.datum_features.add([Arc::new(DatumFeature { id: datum, view, controls: edge(), at: [0.0, -20.0], letters: "A".into() })]);
    let frame = d.allocate_id(&mut ids).unwrap();
    let zone = Zone { value_mm: 0.05, shape: ZoneShape::Width, material: None, projected_height_mm: None };
    let datums = vec![DatumReference { identifier: "A".into(), material: None }];
    d.feature_frames.add([Arc::new(FeatureFrame {
        id: frame,
        view,
        controls: edge(),
        at: [10.0, 30.0],
        characteristic: Characteristic::Parallelism,
        zone,
        datums,
    })]);
    let mark = d.allocate_id(&mut ids).unwrap();
    let stroke = Piece::Stroke { path: vec![Seg2::Line { a: Vec2::new(-5.0, 0.0), b: Vec2::new(5.0, 0.0) }], closed: false, line: LineKind::Visible };
    d.symbols.add([Arc::new(Symbol { id: mark, name: "Mark".into(), pieces: vec![stroke] })]);
    let mut placed = Vec::new();
    for anchor in [Anchor::Sheet(sheet), Anchor::View(view)] {
        let id = d.allocate_id(&mut ids).unwrap();
        d.placed_symbols.add([Arc::new(PlacedSymbol {
            id,
            symbol: mark,
            anchor,
            at: [40.0, 25.0],
            scale: 1.0,
            angle: 0.0,
            answers: BTreeMap::new(),
        })]);
        placed.push(id);
    }
    d.validate().unwrap();
    let refusal = check(&d).unwrap_err().to_string();
    assert!(refusal.contains("feature control frames") && refusal.contains("datum features"), "{refusal}");
    let template = from_drawing(&d).unwrap();
    let reopened = read(&template.to_json().unwrap()).unwrap();
    let created = instantiate(&reopened, "New plate", &BTreeSet::new(), &mut IdSource::seeded(26614)).unwrap();
    for drawing in [&template, &reopened, &created] {
        assert!(drawing.views.is_empty() && drawing.feature_frames.is_empty() && drawing.datum_features.is_empty());
        assert_eq!(drawing.placed_symbols.len(), 1, "only the symbol on the sheet stays");
        check(drawing).unwrap();
    }
    let kept = created.placed_symbols.iter().next().unwrap();
    assert_eq!((template.placed_symbols.iter().next().unwrap().id, kept.anchor.clone()), (placed[0], Anchor::Sheet(created.sheets[0].id)));
    assert!(!template.object_ids().any(|id| id == kept.id), "the new drawing's copy has an id of its own");
    assert_eq!(kept.symbol, created.symbols.iter().next().unwrap().id, "it names the new drawing's symbol");
    assert_eq!((d.feature_frames.len(), d.datum_features.len(), d.placed_symbols.len()), (1, 1, 2), "the source drawing is unchanged");
}

/// A template's hatch for each material (#30410) is saved with it and comes with every new drawing
/// made from it. Applied to a drawing, it replaces the drawing's hatch for the same material (named
/// in any case) and adds the ones the drawing lacks; the drawing's own others stay.
#[test]
fn a_templates_material_hatches_come_with_its_drawings() {
    use super::super::hatch::Pattern;
    use super::super::material_hatch::MaterialHatch;
    let hatch = |material: &str, pattern: Pattern, scale: f64| MaterialHatch { material: material.into(), pattern, scale, angle: 0.0 };
    let mut template = made("iso-a3-part");
    template.material_hatches = vec![hatch("Plywood", Pattern::lines_45(), 3.0), hatch("MDF", Pattern::cross_hatch(), 2.0)];
    check(&template).unwrap();
    let read = read(&template.to_json().unwrap()).unwrap();
    assert_eq!(read.material_hatches, template.material_hatches);
    let made_from = instantiate(&template, "Cabinet", &BTreeSet::from([template.id]), &mut IdSource::seeded(2)).unwrap();
    assert_eq!(made_from.material_hatches, template.material_hatches);

    let mut d = made("iso-a3-part");
    d.material_hatches = vec![hatch("plywood", Pattern::cross_hatch(), 1.0), hatch("Oak", Pattern::lines_45(), 2.0)];
    let (applied, _) = apply(&d, &template, &mut IdSource::seeded(3)).unwrap();
    let names: Vec<(&str, &str, f64)> = applied.material_hatches.iter().map(|h| (h.material.as_str(), h.pattern.name.as_str(), h.scale)).collect();
    assert_eq!(names, [("Plywood", "LINES_45", 3.0), ("Oak", "LINES_45", 2.0), ("MDF", "CROSS_HATCH", 2.0)]);
}

/// A new drawing from a template saved before drawings had a date format (#22084) takes the format
/// new drawings have; a format the template chose is the new drawing's, the computer's own order too.
#[test]
fn a_new_drawing_from_an_older_template_dates_as_a_new_one() {
    use solidcraft_geom::date::DateFormat;
    let mut template = made("iso-a3-part");
    for (older, saved, taken) in [
        (true, DateFormat::Computer, DateFormat::Iso),
        (false, DateFormat::Computer, DateFormat::Computer),
        (false, DateFormat::Iso, DateFormat::Iso),
        (true, DateFormat::MonthDayYearSlash, DateFormat::MonthDayYearSlash),
    ] {
        (template.prints_as_saved, template.dates) = (older, saved);
        let drawing = instantiate(&template, "Bracket drawing", &BTreeSet::new(), &mut IdSource::seeded(9)).unwrap();
        assert_eq!((drawing.dates, drawing.prints_as_saved), (taken, false), "older {older}: {saved:?}");
    }
}
