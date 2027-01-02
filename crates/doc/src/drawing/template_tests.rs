use solidcraft_geom::cell::{Content, Projection};
use solidcraft_geom::drawing_sheet::SheetSize;
use solidcraft_geom::title_block;

use super::*;
use crate::drawing::tests::plate;
use crate::drawing::{Sheet, gost};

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
    let iso: Vec<&str> = BUILT_INS.iter().copied().filter(|name| name.starts_with("iso-")).collect();
    assert_eq!(iso.len(), 10);
    for name in iso {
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
        Arc::new(SheetSketch {
            id,
            owner: Owner::Sheet(sheet),
            name: name.into(),
            sketch: solidcraft_sketch::Sketch::new(),
            format,
            weights: Default::default(),
        })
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
        rotation: 0.0,
        branches: Vec::new(),
        hardware: None,
        joint: None,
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
        tolerance_text: String::new(),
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

/// The GOST built-ins (#20015): each size for a part and for an assembly, in Russian, on GOST 2.104's frame with its
/// Form 1 and nothing typed over a cell. A4 stands upright, as 2.104 5.3 puts the block along its short side; the
/// others lie flat. An assembly's Form 1 reads no material (graph 3 is for part drawings). Each is the same bytes
/// every time and fits its sheet. A name with no kind, another size or another case is none.
#[test]
fn every_gost_built_in_is_a_template_on_its_frame() {
    assert_eq!(BUILT_INS.len(), 20);
    for size in ["a4", "a3", "a2", "a1", "a0"] {
        for kind in ["part", "assembly"] {
            let name = format!("gost-{size}-{kind}");
            assert!(BUILT_INS.contains(&name.as_str()), "{name}");
            let d = made(&name);
            check(&d).unwrap();
            assert_eq!(d.sheets.len(), 1, "{name}");
            let sheet = &d.sheets[0];
            let SheetSize::Standard(paper) = sheet.sheet.size else { panic!("{name}: a standard size") };
            assert_eq!(serde_json::to_value(paper).unwrap(), serde_json::json!(size), "{name}");
            let upright = if size == "a4" { Orientation::Portrait } else { Orientation::Landscape };
            assert_eq!((sheet.sheet.orientation, &sheet.border), (upright, &Some(gost::border())), "{name}");
            assert_eq!(sheet.title_block, Some(gost::form_1(kind == "assembly")), "{name}: Form 1");
            assert!(sheet.title_block_overrides.is_empty(), "{name}");
            sheet.title_block_layout().unwrap().unwrap();
            assert_eq!((d.language.as_str(), d.name.clone()), ("ru", format!("GOST {}", size.to_uppercase())), "{name}");
            assert_eq!(d.font, gost::FONT_FAMILY, "{name}: GOST italic lettering");
            assert_eq!((title(&name), assembly(&name)), (Some(d.name.clone()), Some(kind == "assembly")), "{name}");
            assert_eq!(d.to_json().unwrap(), made(&name).to_json().unwrap(), "{name}: the same bytes");
        }
    }
    for name in ["gost-a3", "gost-a5-part", "gost-A3-part", "gost-a3-parts", "gost-", "GOST-a3-part"] {
        assert!(built_in(name).is_none() && title(name).is_none() && assembly(name).is_none(), "{name}");
    }
}

/// The cell `name` of `block`, as `[x0, y0, x1, y1]` from its lower-right corner.
fn cell_at(block: &TitleBlock, name: &str) -> [f64; 4] {
    block.cells.iter().find(|cell| cell.name == name).unwrap_or_else(|| panic!("no cell {name}")).rect_mm
}

/// The words cell `name` of `block` prints as written.
fn words(block: &TitleBlock, name: &str) -> String {
    let cell = block.cells.iter().find(|cell| cell.name == name).unwrap_or_else(|| panic!("no cell {name}"));
    let CellKind::Text(text) = &cell.kind else { panic!("{name} shows text") };
    text.content.0.iter().map(|part| if let Part::Text(text) = part { text.as_str() } else { "" }).collect()
}

/// GOST 2.104-2006's Forms 1 (185 x 55 mm), 2 (185 x 40 mm) and 2a (185 x 15 mm), cell for cell as
/// its figures give them: the change table and the signatures in 5 mm rows on the left, graphs 1 to
/// 9 on the right. The cells tile each block, so every line of the figure is drawn. Their outlines
/// are 0.5 mm and their inner lines 0.25 mm, GOST 2.303's thinnest main line and its half: then a
/// 2.5 mm caption fits a 5 mm row on the outline by the cell text rule, as it wouldn't in ISO's 0.7
/// and 0.35 mm lines. Each block fits the frame of every GOST size, an upright A4's exactly.
#[test]
fn gost_forms_are_cell_for_cell_its_figures() {
    use solidcraft_kernel::api::Vec2;
    let tiled = |block: &TitleBlock| block.cells.iter().map(|c| (c.rect_mm[2] - c.rect_mm[0]) * (c.rect_mm[3] - c.rect_mm[1])).sum::<f64>();
    for assembly in [false, true] {
        let form = gost::form_1(assembly);
        form.validate().unwrap();
        assert_eq!((form.size_mm, form.outline_line_mm, form.cell_line_mm, form.cells.len()), (Vec2::new(185.0, 55.0), 0.5, 0.25, 63));
        assert_eq!(tiled(&form), 185.0 * 55.0, "no gap and no overlap");
        let figure = [
            ("change_4_number", [-185.0, 50.0, -178.0, 55.0]),
            ("change_1_date", [-130.0, 35.0, -120.0, 40.0]),
            ("change_number_heading", [-185.0, 30.0, -178.0, 35.0]),
            ("change_sheet_heading", [-178.0, 30.0, -168.0, 35.0]),
            ("change_document_heading", [-168.0, 30.0, -145.0, 35.0]),
            ("change_signature_heading", [-145.0, 30.0, -130.0, 35.0]),
            ("change_date_heading", [-130.0, 30.0, -120.0, 35.0]),
            ("developed_role", [-185.0, 25.0, -168.0, 30.0]),
            ("developed_name", [-168.0, 25.0, -145.0, 30.0]),
            ("developed_signature", [-145.0, 25.0, -130.0, 30.0]),
            ("developed_date", [-130.0, 25.0, -120.0, 30.0]),
            ("approved_role", [-185.0, 0.0, -168.0, 5.0]),
            ("identification_number", [-120.0, 40.0, 0.0, 55.0]),
            ("title", [-120.0, 15.0, -50.0, 40.0]),
            ("material", [-120.0, 0.0, -50.0, 15.0]),
            ("letter_heading", [-50.0, 35.0, -35.0, 40.0]),
            ("mass_heading", [-35.0, 35.0, -18.0, 40.0]),
            ("scale_heading", [-18.0, 35.0, 0.0, 40.0]),
            ("letter_1", [-50.0, 20.0, -45.0, 35.0]),
            ("letter_3", [-40.0, 20.0, -35.0, 35.0]),
            ("mass", [-35.0, 20.0, -18.0, 35.0]),
            ("scale", [-18.0, 20.0, 0.0, 35.0]),
            ("sheet", [-50.0, 15.0, -30.0, 20.0]),
            ("sheet_count", [-30.0, 15.0, 0.0, 20.0]),
            ("legal_owner", [-50.0, 0.0, 0.0, 15.0]),
        ];
        for (name, rect) in figure {
            assert_eq!(cell_at(&form, name), rect, "{name}");
        }
        let captions = [
            ("change_number_heading", "Изм."),
            ("change_sheet_heading", "Лист"),
            ("change_document_heading", "№ докум."),
            ("change_signature_heading", "Подп."),
            ("change_date_heading", "Дата"),
            ("developed_role", "Разраб."),
            ("checked_role", "Пров."),
            ("technical_check_role", "Т.контр."),
            ("standards_check_role", "Н.контр."),
            ("approved_role", "Утв."),
            ("letter_heading", "Лит."),
            ("mass_heading", "Масса"),
            ("scale_heading", "Масштаб"),
            ("sheet", "Лист "),
            ("sheet_count", "Листов "),
        ];
        for (name, caption) in captions {
            assert_eq!(words(&form, name), caption, "{name}");
        }
        let material = form.cells.iter().find(|cell| cell.name == "material").map(|cell| &cell.kind);
        let reads = matches!(material, Some(CellKind::Text(text)) if !text.content.0.is_empty());
        assert_eq!(reads, !assembly, "graph 3 reads the material on a part drawing only");
        for name in ["title", "material", "legal_owner"] {
            let CellKind::Text(text) = &form.cells.iter().find(|cell| cell.name == name).unwrap().kind else { panic!("{name} shows text") };
            assert!(text.fit.wrap && text.fit.middle, "{name} is wrapped and centred up and down");
        }
        let CellKind::Text(mass) = &form.cells.iter().find(|cell| cell.name == "mass").unwrap().kind else { panic!("mass shows text") };
        assert_eq!(mass.cap_mm, 3.5, "the mass value is as high as the scale beside it");
    }
    let form = gost::form_2();
    form.validate().unwrap();
    assert_eq!((form.size_mm, form.outline_line_mm, form.cell_line_mm, form.cells.len()), (Vec2::new(185.0, 40.0), 0.5, 0.25, 46));
    assert_eq!(tiled(&form), 185.0 * 40.0, "no gap and no overlap");
    for (name, rect) in [
        ("change_2_number", [-185.0, 35.0, -178.0, 40.0]),
        ("change_1_date", [-130.0, 30.0, -120.0, 35.0]),
        ("change_number_heading", [-185.0, 25.0, -178.0, 30.0]),
        ("change_sheet_heading", [-178.0, 25.0, -168.0, 30.0]),
        ("change_document_heading", [-168.0, 25.0, -145.0, 30.0]),
        ("change_signature_heading", [-145.0, 25.0, -130.0, 30.0]),
        ("change_date_heading", [-130.0, 25.0, -120.0, 30.0]),
        ("developed_role", [-185.0, 20.0, -168.0, 25.0]),
        ("developed_name", [-168.0, 20.0, -145.0, 25.0]),
        ("developed_signature", [-145.0, 20.0, -130.0, 25.0]),
        ("developed_date", [-130.0, 20.0, -120.0, 25.0]),
        ("spare_role", [-185.0, 10.0, -168.0, 15.0]),
        ("standards_check_role", [-185.0, 5.0, -168.0, 10.0]),
        ("approved_role", [-185.0, 0.0, -168.0, 5.0]),
        ("identification_number", [-120.0, 25.0, 0.0, 40.0]),
        ("title", [-120.0, 0.0, -50.0, 25.0]),
        ("letter_heading", [-50.0, 20.0, -35.0, 25.0]),
        ("sheet_heading", [-35.0, 20.0, -20.0, 25.0]),
        ("sheet_count_heading", [-20.0, 20.0, 0.0, 25.0]),
        ("letter_1", [-50.0, 15.0, -45.0, 20.0]),
        ("letter_2", [-45.0, 15.0, -40.0, 20.0]),
        ("letter_3", [-40.0, 15.0, -35.0, 20.0]),
        ("sheet", [-35.0, 15.0, -20.0, 20.0]),
        ("sheet_count", [-20.0, 15.0, 0.0, 20.0]),
        ("legal_owner", [-50.0, 0.0, 0.0, 15.0]),
    ] {
        assert_eq!(cell_at(&form, name), rect, "{name}");
    }
    for (name, caption) in [
        ("change_number_heading", "Изм."),
        ("change_sheet_heading", "Лист"),
        ("change_document_heading", "№ докум."),
        ("change_signature_heading", "Подп."),
        ("change_date_heading", "Дата"),
        ("developed_role", "Разраб."),
        ("checked_role", "Пров."),
        ("spare_role", ""),
        ("standards_check_role", "Н.контр."),
        ("approved_role", "Утв."),
        ("letter_heading", "Лит."),
        ("sheet_heading", "Лист"),
        ("sheet_count_heading", "Листов"),
    ] {
        assert_eq!(words(&form, name), caption, "{name}");
    }
    for name in ["title", "legal_owner"] {
        let CellKind::Text(text) = &form.cells.iter().find(|cell| cell.name == name).unwrap().kind else { panic!("{name} shows text") };
        assert!(text.fit.wrap && text.fit.middle, "{name} is wrapped and centred up and down");
    }
    assert!(!form.cells.iter().any(|cell| cell.name == "material"), "Form 2 has no material cell");
    let form = gost::form_2a();
    form.validate().unwrap();
    assert_eq!((form.size_mm, form.outline_line_mm, form.cell_line_mm, form.cells.len()), (Vec2::new(185.0, 15.0), 0.5, 0.25, 18));
    assert_eq!(tiled(&form), 185.0 * 15.0, "no gap and no overlap");
    for (name, rect) in [
        ("change_2_number", [-185.0, 10.0, -178.0, 15.0]),
        ("change_1_date", [-130.0, 5.0, -120.0, 10.0]),
        ("change_number_heading", [-185.0, 0.0, -178.0, 5.0]),
        ("identification_number", [-120.0, 0.0, -10.0, 15.0]),
        ("sheet_heading", [-10.0, 8.0, 0.0, 15.0]),
        ("sheet", [-10.0, 0.0, 0.0, 8.0]),
    ] {
        assert_eq!(cell_at(&form, name), rect, "{name}");
    }
    assert_eq!((words(&form, "change_number_heading"), words(&form, "sheet_heading")), ("Изм.".to_string(), "Лист".to_string()));
    // ISO's lines would leave a 2.5 mm caption on the outline no room: 5 - 0.7 / 2 - 0.35 / 2 - 2 < 2.5.
    let mut iso_lines = gost::form_1(false);
    (iso_lines.outline_line_mm, iso_lines.cell_line_mm) = (0.7, 0.35);
    assert!(iso_lines.validate().is_err());
    // The frame of every GOST size holds both blocks, an upright A4's to the millimetre.
    let papers = [(PaperSize::A4, Orientation::Portrait), (PaperSize::A3, Orientation::Portrait)]
        .into_iter()
        .chain([PaperSize::A3, PaperSize::A2, PaperSize::A1, PaperSize::A0].map(|size| (size, Orientation::Landscape)));
    for (size, orientation) in papers {
        let frame = gost::border().layout(&drawing_sheet::Sheet::standard(size, orientation)).unwrap();
        for block in [gost::form_1(false), gost::form_2(), gost::form_2a()] {
            let placed = block.layout(&frame).unwrap();
            if size == PaperSize::A4 {
                assert_eq!(placed.outline.min.x, frame.drawing_border.min.x, "A4: the block is as wide as the frame");
            }
        }
    }
}

/// GOST 2.104's frame: 20 mm on the left for binding and 5 mm elsewhere, its line a 0.5 mm main line,
/// with its additional columns and format label, and no ISO reference fields, zone labels, centring
/// or trimming marks.
#[test]
fn the_gost_frame_is_20_mm_on_the_left_and_5_elsewhere() {
    use solidcraft_kernel::api::Vec2;
    let profile = gost::border();
    profile.validate().unwrap();
    let frame = profile.layout(&drawing_sheet::Sheet::standard(PaperSize::A3, Orientation::Landscape)).unwrap();
    assert_eq!((frame.drawing_border.min, frame.drawing_border.max), (Vec2::new(20.0, 5.0), Vec2::new(415.0, 292.0)));
    assert_eq!(frame.drawing_border_line_mm, 0.5);
    assert!(frame.columns.is_empty() && frame.rows.is_empty());
    assert!(frame.centring_marks.is_empty() && frame.trimming_marks.is_empty());
    assert!(frame.gost_2_104);
    let labels = frame.frame_labels();
    assert_eq!(labels.len(), 8, "seven column captions and the format label");
    let texts: Vec<&str> = labels.iter().map(|label| label.text.as_str()).collect();
    assert_eq!(texts, ["Перв. примен.", "Справ. №", "Инв. № подл.", "Подп. и дата", "Взам. инв. №", "Инв. № дубл.", "Подп. и дата", "Формат A3",]);
    for label in labels.iter().filter(|label| label.text != "Формат A3") {
        assert_eq!(label.angle, std::f64::consts::FRAC_PI_2, "{} reads up the sheet", label.text);
        assert!(label.at.x > 8.0 && label.at.x < 13.0, "{} sits in the 5 mm caption column", label.text);
    }
    let format = labels.iter().find(|label| label.text == "Формат A3").unwrap();
    assert_eq!((format.angle, format.align), (0.0, solidcraft_geom::drawing_sheet::LabelAlign::Right));
    assert_eq!(format.at.x, 400.0, "15 mm left of the frame's right side");
    let fields = frame.frame_fields();
    assert_eq!(fields.len(), 8, "the duplicate designation and seven fillable values");
    let duplicate = &fields[0];
    assert_eq!((duplicate.name, duplicate.angle), ("identification_number", std::f64::consts::PI));
    assert_eq!((duplicate.rect.min, duplicate.rect.max), (Vec2::new(20.0, 278.0), Vec2::new(90.0, 292.0)));
    assert_eq!(duplicate.cap_mm, 5.0);
    assert_eq!(
        fields[1..].iter().map(|field| field.name).collect::<Vec<_>>(),
        [
            "frame_first_used",
            "frame_reference_number",
            "frame_original_inventory_number",
            "frame_original_signature_date",
            "frame_replacement_inventory_number",
            "frame_duplicate_inventory_number",
            "frame_release_signature_date",
        ]
    );
    for field in &fields[1..] {
        assert_eq!(field.angle, std::f64::consts::FRAC_PI_2, "{} reads up the sheet", field.name);
        assert!(field.rect.min.x >= 13.0 - 1e-9 && field.rect.max.x <= 20.0 + 1e-9, "{} fills the 7 mm value column", field.name);
    }
    let groups = frame.paper(1);
    assert_eq!(groups.len(), 2, "the frame and its line work");
    assert_eq!(
        (groups[0].items.len(), groups[1].items.len()),
        (1, 11),
        "frame plus the two column groups, their dividers and the duplicate designation box"
    );
}

/// A sheet's title block by name (`drawing.sheet.add` and `drawing.sheet.set`): the built-in, ISO 7200 and compact
/// ISO blocks and GOST's Forms 1 (a part's and an assembly's), 2 and 2a. `BLOCK_NAMES` lists each name once.
/// Another name is none.
#[test]
fn a_title_block_by_name() {
    assert_eq!(named_block("built-in"), Some(title_block::default_block()));
    assert_eq!(named_block("iso-7200"), Some(title_block::iso_7200_block()));
    assert_eq!(named_block("compact"), Some(title_block::compact_block()));
    assert_eq!(named_block("gost-form-1"), Some(gost::form_1(false)));
    assert_eq!(named_block("gost-form-1-assembly"), Some(gost::form_1(true)));
    assert_eq!(named_block("gost-form-2"), Some(gost::form_2()));
    assert_eq!(named_block("gost-form-2a"), Some(gost::form_2a()));
    for name in ["gost-form-2b", "gost-form-1a", "GOST-form-1", "builtin", ""] {
        assert_eq!(named_block(name), None, "{name}");
    }
    assert_eq!(BLOCK_NAMES, ["built-in", "iso-7200", "compact", "gost-form-1", "gost-form-1-assembly", "gost-form-2", "gost-form-2a"]);
}

/// Every block a built-in template places can be named, so a panel shows its name, not Custom.
#[test]
fn every_built_in_templates_block_has_a_name() {
    for name in BUILT_INS {
        let block = made(name).sheets[0].title_block.clone();
        assert!(BLOCK_NAMES.iter().any(|named| named_block(named) == block), "{name}");
    }
}
