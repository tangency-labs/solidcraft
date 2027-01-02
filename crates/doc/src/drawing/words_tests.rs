use serde_json::json;

use super::*;
use crate::drawing::template::built_in;
use crate::drawing::tests::{plate, saved_by_0_69_0};
use crate::drawing::view::ViewLabel;
use crate::format::DRAWING;

/// [`plate`] with everything a new drawing's records have that a release from before them can't read:
/// the built-in title block and its template's words over two cells, a parts list, a revision table and
/// a labelled view.
fn worded() -> Drawing {
    use crate::drawing::SheetComponent;
    use crate::drawing::table::{Kind, PartsList, SheetTable};
    let mut d = plate();
    let made = built_in("iso-a3-part").unwrap().unwrap();
    let sheet = Arc::make_mut(&mut d.sheets[0]);
    sheet.title_block = made.sheets[0].title_block.clone();
    sheet.title_block_overrides = made.sheets[0].title_block_overrides.clone();
    let sheet = sheet.id;
    let list = Kind::PartsList(PartsList {
        of: SheetComponent { source: d.sources[0].id, component: 0 },
        view: Default::default(),
        group: Default::default(),
        fold: false,
        purchased_contents: false,
        mass: Default::default(),
        hardware: false,
    });
    let mut id_source = ids::IdSource::seeded(19884);
    for kind in [list, Kind::Revision] {
        let id = d.allocate_id(&mut id_source).unwrap();
        d.tables.add([Arc::new(SheetTable { id, sheet, table: kind.default_table(), place: kind.default_place(), kind })]);
    }
    let view = d.views.iter_mut().find(|view| view.sheet == sheet).unwrap();
    Arc::make_mut(view).label = Some(ViewLabel::given("A".into()));
    d.validate().unwrap();
    d
}

/// Every key in `v`, and every text.
fn walk(v: &Value, each: &mut impl FnMut(&str, &Value)) {
    match v {
        Value::Array(list) => list.iter().for_each(|v| walk(v, each)),
        Value::Object(map) => map.iter().for_each(|(key, v)| {
            each(key, v);
            walk(v, each);
        }),
        _ => {}
    }
}

/// A new drawing's sheets, tables and views are saved as 0.69.0 saved them (#22084), so it opens them:
/// each word as its English text, each start or end as a side of the paper, and no date's hint, a key it
/// doesn't know. What that leaves out is at the top level, where it keeps a field it can't read, and
/// comes back whole, the same bytes the second time. The same in a plain JSON design.
#[test]
fn a_new_drawings_records_are_saved_as_a_release_from_before_reads_them() {
    let d = worded();
    let saved: Value = serde_json::from_str(&d.to_json().unwrap()).unwrap();
    let mut design = crate::Document::new("Plate");
    design.drawings = vec![Arc::new(d.clone())];
    let inline: Value = serde_json::from_str(&design.to_json()).unwrap();
    for saved in [&saved, &inline["drawings"][0]] {
        for list in ["sheets", "tables", "views"] {
            walk(&saved[list], &mut |key, value| {
                assert!(!["message", "date_format"].contains(&key), "{list}: {key} {value}");
                assert!(key != "align" || ["left", "centre", "right"].iter().any(|side| value == side), "{list}: {key} {value}");
            });
        }
        // A label as 0.69.0's own file has it: these two keys and no other.
        let label = |of: &Value| of["sheets"][0]["title_block"]["cells"][0]["label"].clone();
        let keys = |label: Value| label.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!((label(saved)["text"].as_str(), keys(label(saved))), (Some("Title"), keys(label(&saved_by_0_69_0()))));
        let note = |of: &Value| of["sheets"][0]["title_block_overrides"]["general_tolerances"].clone();
        assert_eq!(note(saved), note(&saved_by_0_69_0()));
        // The reference reads the drawing's number to a release that has no file name to read, which would
        // set the whole sheet aside for a field it doesn't know.
        let reference = &saved["sheets"][0]["title_block"]["cells"][1];
        assert_eq!((&reference["name"], &reference["kind"]["text"]["content"][0]["field"]["key"]), (&json!("reference"), &json!("number")));
        assert!(saved["tables"].as_array().unwrap().iter().any(|table| table["table"]["columns"][1]["heading"] == "QTY"));
        assert!(saved["views"].as_array().unwrap().iter().any(|view| view["label"]["words"] == "VIEW"));
        assert!(saved[FIELD].as_object().is_some_and(|asides| asides.len() > 19), "{}", saved[FIELD]);
        assert_eq!(Drawing::from_json(&saved.to_string()).unwrap(), d, "read back whole");
        assert_eq!(Drawing::from_value(saved.clone()).unwrap(), d);
    }
    assert_eq!(Drawing::from_json(&d.to_json().unwrap()).unwrap().to_json().unwrap(), d.to_json().unwrap(), "the same bytes");
    // The field's keys name an object without being its id, and no text in it is one: 0.69.2 takes any text that
    // reads as an id for a reference, and won't delete that object.
    walk(&saved[FIELD], &mut |key, value| {
        assert!(ids::decode(key).is_none() && value.as_str().and_then(ids::decode).is_none(), "{key}: {value}");
    });
    // A drawing with only typed words saves no such field.
    assert!(serde_json::from_str::<Value>(&plate().to_json().unwrap()).unwrap().get(FIELD).is_none());
}

/// A built-in message typed over a GOST frame-only value keeps its message identity across a
/// save and reopen, even though no title-block cell has its name.
#[test]
fn a_frame_only_override_keeps_its_message_across_save_and_reopen() {
    let mut d = built_in("gost-a3-part").unwrap().unwrap();
    let text = PaperText::built_in("drawing.paper.template.part_type");
    Arc::make_mut(&mut d.sheets[0]).title_block_overrides.insert("frame_first_used".into(), text.clone());
    d.validate().unwrap();
    let saved: Value = serde_json::from_str(&d.to_json().unwrap()).unwrap();
    assert!(saved[FIELD].as_object().is_some_and(|asides| asides.keys().any(|key| key.ends_with("/frame_first_used"))), "{}", saved[FIELD]);
    let reopened = Drawing::from_json(&saved.to_string()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.sheets[0].title_block_overrides["frame_first_used"], text);
    assert_eq!(reopened.sheets[0].title_block_overrides["frame_first_used"].message(), Some("drawing.paper.template.part_type"));
}

/// Random words in every place that holds one: any built-in message, one this build doesn't know, a typed
/// text, and a typed text that reads just as a message's English does; any side; a date's hint or none. Saved,
/// opened and saved again, each drawing is the same drawing and the same bytes, and what is typed stays typed.
#[test]
fn random_words_are_the_same_bytes_saved_opened_and_saved_again() {
    let mut seed = 0x2208_4a5e_d1ff_0001u64;
    let mut next = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    let mut texts = std::collections::BTreeSet::new();
    for case in 0..300 {
        let mut word = || match next(5) {
            0 | 1 => PaperText::built_in(MESSAGES[next(MESSAGES.len())].0),
            2 => PaperText::built_in("drawing.paper.cell.from_a_later_build"),
            3 => PaperText::typed(MESSAGES[next(MESSAGES.len())].1),
            _ => PaperText::typed(["", "Benennung", "\u{5e9}\u{5dd}", "{\"message\": \"x\"}", "  a  b "][next(5)]),
        };
        let mut d = worded();
        let mut words: Vec<PaperText> = (0..400).map(|_| word()).collect();
        let mut sides = (0..400).map(|_| [CellAlign::Left, CellAlign::Centre, CellAlign::Right, CellAlign::Start, CellAlign::End][next(5)]);
        let mut word = || words.pop().unwrap();
        let sheet = Arc::make_mut(&mut d.sheets[0]);
        for over in sheet.title_block_overrides.values_mut() {
            *over = word();
        }
        for (at, cell) in sheet.title_block.as_mut().unwrap().cells.iter_mut().enumerate() {
            if let Some(label) = &mut cell.label {
                (label.text, label.align) = (word(), sides.next().unwrap());
            }
            if let CellKind::Text(text) = &mut cell.kind {
                (text.align, text.date_format) = (sides.next().unwrap(), (at + case) % 3 == 0);
                // Some cells read the file's name, the drawing's number or both, in any order.
                let read = |key: &str| Part::Field { source: Source::Drawing, key: key.into(), format: Default::default() };
                let (name, number) = (read("file_name"), read("number"));
                match (at * 7 + case) % 6 {
                    0 => text.content = Content(vec![name]),
                    1 => text.content = Content(vec![number.clone(), name, Part::Text("-".into()), number]),
                    2 => text.content = Content(vec![number]),
                    // And some the title or the name of what the sheet documents.
                    3 => {
                        let of = |key: &str| Part::Field { source: Source::Component, key: key.into(), format: Default::default() };
                        text.content = Content(vec![of("title"), Part::Text(" / ".into()), of("name")]);
                    }
                    _ => {}
                }
            }
        }
        for table in d.tables.iter_mut() {
            for column in &mut Arc::make_mut(table).table.columns {
                (column.heading, column.align) = (word(), sides.next().unwrap());
            }
        }
        for view in d.views.iter_mut().filter(|view| view.label.is_some()) {
            let label = Arc::make_mut(view).label.as_mut().unwrap();
            (label.words, label.scale_words) = (word(), word());
        }
        // A text a drawing refuses (an empty heading) is not what is tested here.
        let Ok(saved) = d.validate().and_then(|()| d.to_json()) else { continue };
        let read = Drawing::from_json(&saved).unwrap_or_else(|e| panic!("case {case}: {e}"));
        assert_eq!(read, d, "case {case}");
        assert_eq!(read.to_json().unwrap(), saved, "case {case}");
        texts.insert(saved);
    }
    assert!(texts.len() > 60, "only {} of 300 were drawings", texts.len());
}

/// What another release changed since is its own: a label typed over, a side moved and a cell or a table
/// gone keep what that release saved, and the rest comes back as messages.
#[test]
fn what_another_release_changed_stays_as_it_left_it() {
    let d = worded();
    let mut saved: Value = serde_json::from_str(&d.to_json().unwrap()).unwrap();
    let cells = saved["sheets"][0]["title_block"]["cells"].as_array_mut().unwrap();
    cells[0]["label"]["text"] = json!("Benennung");
    cells[0]["kind"]["text"]["align"] = json!("right");
    cells.retain(|cell| cell["name"] != "finish");
    // The reference's own value typed anew there, and a part put before it, which moves its place.
    let typed = json!({"text": "No. "});
    cells[1]["kind"]["text"]["content"].as_array_mut().unwrap().insert(0, typed);
    saved["sheets"][0]["title_block_overrides"]["material"] = json!("Sketch");
    saved["tables"].as_array_mut().unwrap().remove(0);
    let read = Drawing::from_json(&saved.to_string()).unwrap();
    let sheet = &read.sheets[0];
    let block = sheet.title_block.as_ref().unwrap();
    let label = |name: &str| block.cells.iter().find(|cell| cell.name == name).unwrap().label.as_ref().unwrap();
    assert_eq!((label("title").text.typed_text(), label("title").align), (Some("Benennung"), CellAlign::Start));
    let CellKind::Text(title) = &block.cells[0].kind else { panic!("the title cell is text") };
    assert_eq!(title.align, CellAlign::Right);
    assert_eq!(label("mass").text.message(), Some("drawing.paper.cell.mass"));
    assert_eq!(sheet.title_block_overrides["material"].typed_text(), Some("Sketch"));
    let CellKind::Text(reference) = &block.cells[1].kind else { panic!("the reference cell is text") };
    assert!(matches!(&reference.content.0[..], [Part::Text(_), Part::Field { key, .. }] if key == "number"), "{:?}", reference.content);
    assert_eq!(sheet.title_block_overrides["general_tolerances"].message(), Some("drawing.paper.template.part_note"));
    assert_eq!(read.tables.len(), 1);
}

/// A later build's drawing with a sheet this build can't read keeps that sheet's words with it: saved
/// again, both are as they came. A later build's own way of keeping its words is kept too, and the words
/// then read in English.
#[test]
fn a_newer_drawings_words_go_back_with_the_sheet_this_build_cant_read() {
    let mut newer: Value = serde_json::from_str(&worded().to_json().unwrap()).unwrap();
    newer["format"] = json!(DRAWING.format_string(DRAWING.current() + 1));
    let mut unread = newer.clone();
    let mut second = unread["sheets"][0].clone();
    second["id"] = json!("2000000000001");
    second["future_fold"] = json!(true);
    unread["sheets"].as_array_mut().unwrap().push(second);
    unread[FIELD]["2000000000001/title"] = unread[FIELD][format!("{}/title", unread["sheets"][0]["id"].as_str().unwrap())].clone();
    let opened = Drawing::from_json(&unread.to_string()).unwrap();
    assert!(opened.newer_file.is_some() && opened.sheets.iter().all(|sheet| ids::encode(sheet.id) != "2000000000001"), "set aside");
    let again: Value = serde_json::from_str(&opened.to_json().unwrap()).unwrap();
    assert_eq!(again[FIELD], unread[FIELD]);

    newer[FIELD] = json!([{"later": "way"}]);
    let opened = Drawing::from_json(&newer.to_string()).unwrap();
    let label = opened.sheets[0].title_block.as_ref().unwrap().cells[0].label.as_ref().unwrap();
    assert_eq!(label.text.typed_text(), Some("Title"));
    assert_eq!(serde_json::from_str::<Value>(&opened.to_json().unwrap()).unwrap()[FIELD], newer[FIELD]);
}

/// A word a later build added prints the text its file has for it, and goes back into the file as it
/// came, wherever a word can be; typed over here, it is only the text (#22084).
#[test]
fn a_later_builds_word_prints_its_text_and_is_kept() {
    let mut later: Value = serde_json::from_str(&worded().to_json().unwrap()).unwrap();
    let sheet = later["sheets"][0]["id"].as_str().unwrap().to_string();
    let table = later["tables"][0]["id"].as_str().unwrap().to_string();
    let column = later["tables"][0]["table"]["columns"][0]["name"].as_str().unwrap().to_string();
    let message = |id: &str, text: &str| json!({"message": id, "text": text});
    later["sheets"][0]["title_block"]["cells"][0]["label"]["text"] = json!("Inspected by");
    later[FIELD][format!("{sheet}/title")]["words"] = message("drawing.paper.cell.inspected_by", "Inspected by");
    later["tables"][0]["table"]["columns"][0]["heading"] = json!("LOT");
    later[FIELD][format!("{table}/{column}")]["words"] = message("drawing.paper.heading.lot", "LOT");
    later["sheets"][0]["title_block_overrides"]["general_tolerances"] = json!("See the plan");
    later[FIELD][format!("{sheet}/general_tolerances")]["value"] = message("drawing.paper.template.plan_note", "See the plan");

    let mut read = Drawing::from_json(&later.to_string()).unwrap();
    let label = &read.sheets[0].title_block.as_ref().unwrap().cells[0].label.as_ref().unwrap().text;
    assert_eq!((label.message(), label.otherwise()), (Some("drawing.paper.cell.inspected_by"), Some("Inspected by")));
    assert_eq!(read.tables.iter().next().unwrap().table.columns[0].heading.otherwise(), Some("LOT"));
    let again: Value = serde_json::from_str(&read.to_json().unwrap()).unwrap();
    assert_eq!(again, later, "saved again as it came");

    let typed = Arc::make_mut(&mut read.sheets[0]).title_block.as_mut().unwrap().cells[0].label.as_mut().unwrap();
    typed.text = PaperText::typed("Checked by");
    let again: Value = serde_json::from_str(&read.to_json().unwrap()).unwrap();
    assert_eq!(again["sheets"][0]["title_block"]["cells"][0]["label"]["text"], json!("Checked by"));
    assert!(again[FIELD][format!("{sheet}/title")].get("words").is_none(), "{again}");
}

/// A value another release put a field of the same kind into keeps the fields where that release has
/// them: which of them read the file's name isn't known any more, so none is changed (#22084).
#[test]
fn a_file_name_isnt_put_back_over_a_number_added_before_it() {
    let mut saved: Value = serde_json::from_str(&worded().to_json().unwrap()).unwrap();
    let cells = saved["sheets"][0]["title_block"]["cells"].as_array_mut().unwrap();
    let content = cells.iter_mut().find(|cell| cell["name"] == "reference").unwrap()["kind"]["text"]["content"].as_array_mut().unwrap();
    let number = content[0].clone();
    assert_eq!(number["field"]["key"], json!("number"), "{number}");
    content.insert(0, number);
    let read = Drawing::from_json(&saved.to_string()).unwrap();
    let cell = read.sheets[0].title_block.as_ref().unwrap().cells.iter().find(|cell| cell.name == "reference").unwrap();
    let CellKind::Text(reference) = &cell.kind else { panic!("the reference cell is text") };
    assert!(reference.content.0.iter().all(|part| matches!(part, Part::Field { key, .. } if key == "number")), "{:?}", reference.content);
    assert_eq!(reference.content.0.len(), 2);
}

/// The table is sorted by id, each once, with an English text for each.
#[test]
fn every_message_has_its_english_once() {
    assert!(MESSAGES.windows(2).all(|pair| pair[0].0 < pair[1].0));
    assert!(MESSAGES.iter().all(|(id, text)| !text.is_empty() && PaperText::built_in(id).check().is_ok()));
    assert_eq!((english("drawing.paper.cell.title"), english("drawing.paper.no_such_word")), (Some("Title"), None));
}

/// A drawing saved by 0.69.0 is marked as it opens to print what it doesn't save as it did (#22084): its
/// numbers with a point under a comma profile, and the names SolidCraft gives in English under a French
/// drawing. The mark is saved. A new drawing has none, and neither has one made from it as a template.
#[test]
fn an_older_drawing_is_marked_to_print_as_it_did() {
    use crate::display_units::DecimalMarker;
    let mut saved = saved_by_0_69_0();
    saved["language"] = json!("fr");
    // ISO 129-1's built-in profile as 0.69.0 saves it.
    saved["drafting_profile"] = json!({
        "id": "iso_129_1", "version": 1, "name": "ISO 129-1", "edition": "ISO 129-1:2018",
        "number": {"marker": "comma", "groups": false, "leading_zero": true, "trailing_zeros": true, "ties": "half_even"},
        "length_decimals": 2, "angle_decimals": 2, "tolerance_decimals": 2, "repeat": "times"
    });
    let mut d = Drawing::from_json(&saved.to_string()).unwrap();
    assert_eq!((d.prints_as_saved, d.decimal_marker(), d.words_language()), (true, DecimalMarker::Point, "en"));
    assert_eq!(d.dimension_number_format("mm").marker, DecimalMarker::Comma, "its dimensions had the profile's before");
    let again: Value = serde_json::from_str(&d.to_json().unwrap()).unwrap();
    assert_eq!(again["prints_as_saved"], json!(true));
    assert_eq!(Drawing::from_json(&again.to_string()).unwrap(), d);
    d.prints_as_saved = false;
    assert_eq!((d.decimal_marker(), d.words_language()), (DecimalMarker::Comma, "fr"));

    let new = plate();
    assert!(!new.prints_as_saved && !new.to_json().unwrap().contains("prints_as_saved"));
    let mut older = built_in("iso-a3-part").unwrap().unwrap();
    older.prints_as_saved = true;
    let made = crate::drawing::template::instantiate(&older, "New", &BTreeSet::new(), &mut ids::IdSource::seeded(3)).unwrap();
    assert!(!made.prints_as_saved);
}
