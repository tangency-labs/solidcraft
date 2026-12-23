use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_geom::cell::{Content, Format, Source};
use solidcraft_geom::drawing_sheet::{self, DrawingBorderProfile, Orientation, PaperSize};
use solidcraft_geom::title_block::default_block;
use solidcraft_sketch::{List, Paragraph, Rich, Run, RunStyle};

use super::*;
use crate::ids::IdSource;

fn text(t: &str) -> Part {
    Part::Text(t.into())
}

fn field(source: Source, key: &str) -> Part {
    Part::Field { source, key: key.into(), format: Format::default() }
}

fn plain(t: &str) -> RichContent {
    RichContent::plain(&Content(vec![text(t)]))
}

/// "Steel " and a bold "S355".
fn bold() -> RichContent {
    let run = |t: &str, bold| Run { content: text(t), style: RunStyle { bold, ..Default::default() } };
    let paragraph = Paragraph { runs: vec![run("Steel ", false), run("S355", true)], align: None, list: List::None, indent: 0, line_spacing: 1.0 };
    RichContent::new(Rich { paragraphs: vec![paragraph] })
}

/// The part's material, then plain text.
fn linked() -> RichContent {
    RichContent::plain(&Content(vec![field(Source::Component, "material"), text(" stock")]))
}

/// A drawing whose one sheet has the built-in title block, with `cells` typed over it.
fn drawing(cells: &[(&str, RichContent)]) -> Drawing {
    let mut ids = IdSource::seeded(19010);
    let a3 = drawing_sheet::Sheet::standard(PaperSize::A3, Orientation::Landscape);
    let mut d = Drawing::new("Bracket drawing", "en", "Sheet 1", a3, Some(DrawingBorderProfile::iso()), &BTreeSet::new(), &mut ids).unwrap();
    let sheet = Arc::make_mut(&mut d.sheets[0]);
    sheet.title_block = Some(default_block());
    for (name, content) in cells {
        sheet.type_over(name, Some(content.clone()));
    }
    d
}

fn record(d: &Drawing) -> Value {
    serde_json::from_str(&d.to_json().unwrap()).unwrap()
}

/// A cell is typed text, styled content or its block's own, one at a time; content that is only text
/// is kept as the text.
#[test]
fn a_cell_holds_text_or_content_and_one_replaces_the_other() {
    let mut d = drawing(&[]);
    let sheet = Arc::make_mut(&mut d.sheets[0]);
    assert_eq!(sheet.typed("material"), None);
    sheet.type_over("material", Some(plain("See note 3")));
    assert_eq!(sheet.typed("material"), Some(Typed::Text("See note 3")));
    assert!(sheet.title_block_content.is_empty(), "only text: kept as text");
    sheet.type_over("material", Some(bold()));
    assert_eq!(sheet.typed("material"), Some(Typed::Content(&bold())));
    assert!(sheet.title_block_overrides.is_empty(), "the text is replaced");
    sheet.type_over("material", Some(plain("a\nb")));
    assert_eq!(sheet.typed("material"), Some(Typed::Text("a\nb")), "two lines are still text");
    sheet.type_over("material", Some(plain("")));
    assert_eq!(sheet.typed("material"), Some(Typed::Text("")), "typed empty is not the block's own");
    sheet.type_over("material", None);
    assert_eq!(sheet.typed("material"), None);
    d.validate().unwrap();
}

/// Styled and linked cells save beside the sheets and read back equal, with the same bytes again.
/// Plain text saves in its sheet as it did, and a drawing with none of either saves neither field.
#[test]
fn styled_cells_save_beside_the_sheets_and_read_back() {
    let d = drawing(&[("material", bold()), ("title", linked()), ("finish", plain("Zinc"))]);
    let saved = record(&d);
    assert_eq!(saved["sheets"][0]["title_block_overrides"], json!({"finish": "Zinc"}));
    assert!(saved["sheets"][0].get("title_block_content").is_none(), "a sheet an older release must read says nothing of them");
    let cells: Vec<&str> = saved[FIELD].as_array().unwrap().iter().map(|cell| cell["cell"].as_str().unwrap()).collect();
    assert_eq!(cells, ["material", "title"]);
    assert_eq!(saved[FIELD][0]["sheet"], saved["sheets"][0]["id"]);
    let json = d.to_json().unwrap();
    for read in [Drawing::from_json(&json).unwrap(), Drawing::from_value(saved).unwrap()] {
        assert_eq!(read, d);
        assert_eq!(read.to_json().unwrap(), json);
    }
    let none = drawing(&[("finish", plain("Zinc"))]).to_json().unwrap();
    assert!(!none.contains(FIELD), "no styled cell, no new field");
    assert!(!drawing(&[]).to_json().unwrap().contains("title_block_overrides"));
}

/// A plain JSON design keeps its drawings' styled cells and their breaks beside the sheets too, where a
/// release from before them leaves them be, and reads them back.
#[test]
fn a_plain_json_design_keeps_styled_cells_beside_the_sheets() {
    let d = drawing(&[("material", bold()), ("title", plain(JAPANESE))]);
    let mut design = crate::Document::new("Bracket");
    design.drawings = vec![Arc::new(d.clone())];
    let saved: Value = serde_json::from_str(&design.to_json()).unwrap();
    let inline = &saved["drawings"][0];
    assert!([FIELD, BREAKS].iter().all(|field| inline["sheets"][0].get(field).is_none() && inline[field].is_array()), "{inline}");
    assert_eq!(Drawing::from_json(&inline.to_string()).unwrap(), d);
}

/// What an older release leaves behind reads: text it typed over a styled cell wins, and a styled cell
/// on a sheet it removed, or in a cell its block no longer has, is left out.
#[test]
fn a_file_an_older_release_changed_still_reads() {
    let d = drawing(&[("material", bold()), ("title", linked())]);
    let mut typed = record(&d);
    typed["sheets"][0]["title_block_overrides"] = json!({"material": "Oak"});
    let read = Drawing::from_value(typed).unwrap();
    assert_eq!(read.sheets[0].typed("material"), Some(Typed::Text("Oak")));
    assert_eq!(read.sheets[0].typed("title"), Some(Typed::Content(&linked())));
    let mut gone = record(&d);
    gone[FIELD][0]["sheet"] = json!(crate::ids::encode(77));
    gone[FIELD][1]["cell"] = json!("no_such_cell");
    let read = Drawing::from_value(gone).unwrap();
    assert!(read.sheets[0].title_block_content.is_empty());
}

/// A still newer release's cell that can't be read here is kept, and the rest opens.
#[test]
fn a_newer_releases_cell_is_kept_and_the_sheet_opens() {
    let d = drawing(&[("material", bold()), ("title", linked())]);
    let mut newer = record(&d);
    newer["format_pending"].as_array_mut().unwrap().push(json!("a-change-nobody-knows"));
    newer[FIELD][0]["content"][0]["runs"][1]["style"]["glow"] = json!(true);
    let held = newer[FIELD][0].clone();
    let read = Drawing::from_value(newer).unwrap();
    assert_eq!(read.sheets.len(), 1);
    assert_eq!(read.sheets[0].typed("material"), None, "not understood here: the block's own value shows");
    assert_eq!(read.sheets[0].typed("title"), Some(Typed::Content(&linked())));
    let again = record(&read);
    assert!(again[FIELD].as_array().unwrap().contains(&held), "written back as it came: {}", again[FIELD]);
}

/// Japanese, which has no spaces between its words.
const JAPANESE: &str = "すべての角を面取りすること";

/// Plain Japanese or Chinese text typed over a cell also breaks between its characters, which saves beside the
/// sheets with the text it is for; other text saves nothing more, and says so of nothing.
#[test]
fn typed_text_breaks_by_its_script_and_saves_that_beside_the_sheets() {
    let d = drawing(&[("material", plain(JAPANESE)), ("title", plain("PUMP BODY"))]);
    assert_eq!(d.sheets[0].line_breaks("material"), LineBreaks::ByScript);
    assert_eq!(d.sheets[0].line_breaks("title"), LineBreaks::AtSpaces, "no such character: nothing to save");
    let saved = record(&d);
    assert_eq!(saved["sheets"][0]["title_block_overrides"], json!({"material": JAPANESE, "title": "PUMP BODY"}), "the text saves as it did");
    assert!(saved["sheets"][0].get(BREAKS).is_none(), "a sheet an older release must read says nothing of it");
    assert_eq!(saved[BREAKS], json!([{"sheet": saved["sheets"][0]["id"], "cell": "material", "text": JAPANESE}]));
    let json = d.to_json().unwrap();
    for read in [Drawing::from_json(&json).unwrap(), Drawing::from_value(saved).unwrap()] {
        assert_eq!(read, d);
        assert_eq!(read.to_json().unwrap(), json);
    }
    assert!(!drawing(&[("title", plain("PUMP BODY"))]).to_json().unwrap().contains(BREAKS));
}

/// Text saved before it could break so keeps its breaks at spaces, and the same bytes, until it is edited:
/// the same text typed again is no edit. Text an older release typed since breaks at spaces too.
#[test]
fn text_saved_before_keeps_its_breaks_until_it_is_edited() {
    let mut old = record(&drawing(&[("material", plain(JAPANESE))]));
    old.as_object_mut().unwrap().remove(BREAKS);
    let mut d = Drawing::from_value(old.clone()).unwrap();
    assert_eq!(d.sheets[0].line_breaks("material"), LineBreaks::AtSpaces);
    assert_eq!(record(&d), old, "nothing is added to it");
    let sheet = Arc::make_mut(&mut d.sheets[0]);
    sheet.type_text("title", "PUMP".into());
    sheet.type_text("material", JAPANESE.into());
    assert_eq!(sheet.line_breaks("material"), LineBreaks::AtSpaces, "the text it had is no edit");
    sheet.type_text("material", format!("{JAPANESE}。"));
    assert_eq!(sheet.line_breaks("material"), LineBreaks::ByScript);
    // An older release keeps the list and types another text over the cell.
    let mut typed = record(&d);
    typed["sheets"][0]["title_block_overrides"]["material"] = json!("材料は鋼板");
    let read = Drawing::from_value(typed).unwrap();
    assert_eq!(read.sheets[0].typed("material"), Some(Typed::Text("材料は鋼板")));
    assert_eq!(read.sheets[0].line_breaks("material"), LineBreaks::AtSpaces, "the list is of another text");
}

/// What a cell's text breaks by goes with its text: with styled content, the block's own content or a block
/// without the cell in its place, nothing is left.
#[test]
fn a_cells_breaks_go_with_its_text() {
    let changes: [fn(&mut Sheet); 5] = [
        |sheet| sheet.type_over("material", None),
        |sheet| sheet.type_over("material", Some(bold())),
        |sheet| sheet.type_over("material", Some(plain("Oak"))),
        Sheet::clear_typed,
        |sheet| drop(sheet.set_title_block(None)),
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let mut d = drawing(&[("material", plain(JAPANESE))]);
        let sheet = Arc::make_mut(&mut d.sheets[0]);
        change(sheet);
        assert!(sheet.title_block_breaks.is_empty(), "change {at}");
        assert!(!d.to_json().unwrap().contains(BREAKS), "change {at}");
    }
}

/// A field with a key only a later release knows stops nothing: the drawing opens, whichever release says
/// it saved it, and the cell saves as it came.
#[test]
fn a_cell_reading_a_field_this_version_doesnt_know_opens_and_saves_as_it_came() {
    let unknown = RichContent::plain(&Content(vec![field(Source::Component, "weight"), text(" max")]));
    let d = drawing(&[("material", unknown.clone()), ("title", linked())]);
    d.validate().unwrap();
    let same = record(&d);
    let mut later = same.clone();
    later["format_pending"].as_array_mut().unwrap().push(json!("a-change-nobody-knows"));
    for saved in [same, later] {
        let read = Drawing::from_value(saved.clone()).unwrap();
        assert_eq!(read.sheets[0].typed("material"), Some(Typed::Content(&unknown)));
        assert_eq!(read.sheets[0].typed("title"), Some(Typed::Content(&linked())));
        assert_eq!(record(&read)[FIELD], saved[FIELD]);
    }
}

/// A later release's cell that breaks a rule of this one, a word larger than it takes, is set aside and
/// written back; the rest opens.
#[test]
fn a_later_releases_cell_past_this_ones_limits_is_set_aside() {
    let d = drawing(&[("material", bold()), ("title", linked())]);
    let mut later = record(&d);
    later["format_pending"].as_array_mut().unwrap().push(json!("a-change-nobody-knows"));
    later[FIELD][0]["content"][0]["runs"][1]["style"]["size_mm"] = json!(400.0);
    let held = later[FIELD][0].clone();
    let read = Drawing::from_value(later).unwrap();
    assert_eq!(read.sheets[0].typed("material"), None);
    assert_eq!(read.sheets[0].typed("title"), Some(Typed::Content(&linked())));
    assert!(record(&read)[FIELD].as_array().unwrap().contains(&held));
}

/// Each broken rule is refused, naming the cell.
#[test]
fn a_styled_cell_that_breaks_a_rule_is_refused() {
    let refusal = |cell: &str, content: RichContent| {
        let mut d = drawing(&[]);
        Arc::make_mut(&mut d.sheets[0]).title_block_content.insert(cell.into(), content);
        d.validate().unwrap_err().to_string()
    };
    assert!(refusal("projection", bold()).contains("no text cell `projection`"));
    assert!(refusal("nothing", bold()).contains("no text cell `nothing`"));
    let mut huge = bold().rich().clone();
    huge.paragraphs[0].runs[1].style.size_mm = Some(200.0);
    let why = refusal("material", RichContent::new(huge));
    assert!(why.contains("cell `material`") && why.contains("text height is 0.5 to 100 mm"), "{why}");
    let long = RichContent::plain(&Content(vec![field(Source::Sheet, "number"), text(&"x".repeat(5000))]));
    assert!(refusal("material", long).contains("4096 bytes"));
    let bell = RichContent::plain(&Content(vec![field(Source::Sheet, "number"), text("a\u{7}")]));
    assert!(refusal("material", bell).contains("control character"));
    let mut both = drawing(&[("material", bold())]);
    Arc::make_mut(&mut both.sheets[0]).title_block_overrides.insert("material".into(), "Oak".into());
    assert!(both.validate().unwrap_err().to_string().contains("text and styled content"));
}

/// A sheet given another block keeps what is typed over the cells it still has and names the rest,
/// text and content alike; a copied sheet has its own.
#[test]
fn a_changed_block_keeps_the_cells_it_still_has() {
    let mut d = drawing(&[("material", bold()), ("title", linked()), ("finish", plain("Zinc"))]);
    let mut block = d.sheets[0].title_block.clone().unwrap();
    block.cells.retain(|cell| cell.name != "material" && cell.name != "finish");
    let sheet = Arc::make_mut(&mut d.sheets[0]);
    let copy = sheet.clone();
    assert_eq!(sheet.set_title_block(Some(block)), ["finish", "material"]);
    assert_eq!(sheet.typed("title"), Some(Typed::Content(&linked())));
    assert_eq!(copy.typed("material"), Some(Typed::Content(&bold())));
    assert_eq!(sheet.title_block_content.keys().collect::<Vec<_>>(), ["title"]);
}

proptest::proptest! {
    /// Whatever is typed over a cell, it reads back as typed, saves the same bytes twice, and a cell with
    /// only text saves as main saved it.
    #[test]
    fn what_is_typed_reads_back(words in proptest::collection::vec(("[a-zA-Z\u{645}\u{65e5}\u{939} ]{0,8}", proptest::bool::ANY, 0u8..4), 0..6)) {
        let runs = words.iter().map(|(word, bold, kind)| Run {
            content: if *kind == 0 { field(Source::Sheet, "number") } else { text(word) },
            style: RunStyle { bold: *bold, ..Default::default() },
        }).collect();
        let content = RichContent::new(Rich { paragraphs: vec![Paragraph { runs, align: None, list: List::None, indent: 0, line_spacing: 1.0 }] });
        let d = drawing(&[("material", content.clone())]);
        let json = d.to_json().unwrap();
        let read = Drawing::from_json(&json).unwrap();
        proptest::prop_assert_eq!(&read, &d);
        proptest::prop_assert_eq!(read.to_json().unwrap(), json.clone());
        let only_text = words.iter().all(|(word, bold, kind)| *kind != 0 && (!*bold || word.is_empty()));
        if only_text { proptest::prop_assert!(!json.contains(FIELD), "{}", json); }
    }
}
