use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::json;
use solidcraft_geom::cell::{Content, Format, MISSING, Part, Source};
use solidcraft_geom::drawing_sheet::{self, DrawingBorderProfile, Orientation, PaperSize};
use solidcraft_geom::title_block::{CellKind, default_block};

use super::*;
use crate::drawing::fields::{Component, Documented, FieldState, ParamField, ParamGroup, Values, check_block, has_key, unknown_field};
use crate::drawing::{Anchor, Drawing, Note};
use crate::ids::IdSource;
use crate::metadata::{Metadata, Owner};

/// A drawing of one A3 sheet with the built-in block.
fn drawing() -> Drawing {
    let mut ids = IdSource::seeded(19012);
    let a3 = drawing_sheet::Sheet::standard(PaperSize::A3, Orientation::Landscape);
    let mut d = Drawing::new("Bracket drawing", "en", "Sheet 1", a3, Some(DrawingBorderProfile::iso()), &BTreeSet::new(), &mut ids).unwrap();
    Arc::make_mut(&mut d.sheets[0]).title_block = Some(default_block());
    d.validate().unwrap();
    d
}

fn field(source: Source, key: &str) -> Part {
    Part::Field { source, key: key.into(), format: Format::default() }
}

fn param(name: &str, shown: Option<&str>, group: ParamGroup) -> ParamField {
    ParamField { name: name.into(), shown: shown.map(str::to_string), group }
}

/// The design's parameters as the engine hands them in: a user length, a sketch dimension, a feature
/// input in degrees, a text parameter, and one that doesn't evaluate.
fn params() -> Vec<ParamField> {
    vec![
        param("Width", Some("40 mm"), ParamGroup::User),
        param("Label", Some("ACME"), ParamGroup::User),
        param("Broken", None, ParamGroup::User),
        param("d1", Some("12.5 mm"), ParamGroup::Sketch),
        param("Taper", Some("30°"), ParamGroup::Feature),
    ]
}

fn values<'a>(d: &'a Drawing, component: Documented<'a>, parameters: Option<&'a [ParamField]>) -> Values<'a> {
    Values { drawing: d, sheet: 0, component, model_units: Some("mm"), answers: None, parameters }
}

/// A parameter field reads the parameter of the design the sheet documents, by name, in the
/// parameter's own unit: a length with its unit, an angle in degrees, a text parameter its text. One
/// that doesn't evaluate shows nothing, as an empty field does. Any trimmed name without braces is a
/// key: which parameters there are is the design's to say, not the drawing's.
#[test]
fn a_parameter_field_reads_the_documented_designs_parameter_in_its_unit() {
    let d = drawing();
    let params = params();
    let v = values(&d, Documented::Nothing, Some(&params));
    assert!(has_key(Source::Parameter, "Width") && has_key(Source::Parameter, "d1"));
    for bad in ["", " Width", "Width ", "a{b", "a}b", "a\nb"] {
        assert!(!has_key(Source::Parameter, bad), "{bad:?} is no parameter name");
    }
    let parts = vec![
        field(Source::Parameter, "Width"),
        Part::Text(" x ".into()),
        field(Source::Parameter, "Taper"),
        Part::Text(" ".into()),
        field(Source::Parameter, "Label"),
    ];
    assert_eq!(v.text(&Content(parts)), "40 mm x 30° ACME");
    assert_eq!(v.state(Source::Parameter, "d1"), FieldState::Shown("12.5 mm".into()));
    assert_eq!(v.state(Source::Parameter, "Broken"), FieldState::Empty);
    assert_eq!(v.text(&Content(vec![field(Source::Parameter, "Broken")])), MISSING);
}

/// A parameter the design no longer has (deleted, or renamed in a design whose drawing is a file of
/// its own) reads unknown: the field shows missing and is named among the empty ones, never the
/// value it had. Without the design's parameters, a field reads as the documented component's do:
/// lost when the sheet documents a component the design no longer has, else empty.
#[test]
fn a_parameter_the_design_no_longer_has_reads_missing_never_a_stale_value() {
    let d = drawing();
    let params: Vec<ParamField> = params().into_iter().filter(|p| p.name != "Width").collect();
    let content = Content(vec![field(Source::Parameter, "Width")]);
    let v = values(&d, Documented::Nothing, Some(&params));
    assert_eq!(v.state(Source::Parameter, "Width"), FieldState::Unknown);
    assert_eq!(v.text(&content), MISSING);
    assert_eq!(v.empty_fields(&content), ["parameter.Width"]);
    assert_eq!(values(&d, Documented::Gone, None).state(Source::Parameter, "Width"), FieldState::Lost);
    assert_eq!(values(&d, Documented::Nothing, None).state(Source::Parameter, "Width"), FieldState::Empty);
}

/// A parameter field saves as its source `parameter` and its name, reads back the same, and a title
/// block's cell or a note may hold one.
#[test]
fn a_parameter_field_saves_as_its_source_and_name() {
    let part = field(Source::Parameter, "Width");
    let saved = serde_json::to_value(&part).unwrap();
    assert_eq!(saved, json!({"field": {"source": "parameter", "key": "Width", "format": {"unit": null, "decimals": null}}}));
    assert_eq!(serde_json::from_value::<Part>(saved).unwrap(), part);
    assert_eq!(unknown_field(&Content(vec![part.clone()])), None);
    let mut block = default_block();
    let cell = block.cells.iter_mut().find_map(|cell| if let CellKind::Text(text) = &mut cell.kind { Some(text) } else { None }).unwrap();
    cell.content = Content(vec![part]);
    check_block(&block).unwrap();
    block.validate().unwrap();
}

/// A field as typed, `{source.key}`, and back: the form dimension text and Design Info's picks use.
/// Only a key its source has is a field.
#[test]
fn a_field_is_typed_as_its_source_and_key_in_braces() {
    assert_eq!(field_token(Source::Parameter, "Width"), "{parameter.Width}");
    assert_eq!(field_token(Source::Component, "properties.coating"), "{component.properties.coating}");
    assert_eq!(parse_field_token("{parameter.Width}"), Some((Source::Parameter, "Width".to_string())));
    assert_eq!(parse_field_token("{sheet.number}"), Some((Source::Sheet, "number".to_string())));
    assert_eq!(parse_field_token("{component.properties.coating}"), Some((Source::Component, "properties.coating".to_string())));
    for not in ["{parameter.}", "{component.bogus}", "{nothing.x}", "parameter.Width", "{parameter.Width", "{Width}", "{row.part_number}"] {
        assert_eq!(parse_field_token(not), None, "{not}");
    }
}

/// Design Info's rows: every field the sheet can read, by group, as its token and what it reads now
/// (empty when it reads nothing). The design's properties (the documented component's fields and its
/// free properties), the drawing's, the sheet's, the newest revision's, then the parameters by kind.
/// Each row reads what the same field on paper shows.
#[test]
fn design_info_lists_each_field_with_what_it_reads_by_group() {
    let mut d = drawing();
    Arc::make_mut(&mut d.properties).set(Owner::Design, "organization", json!("Tangency Labs")).unwrap();
    Arc::make_mut(&mut d.properties).set(Owner::Design, "description", json!("Bracket, left hand")).unwrap();
    let mut metadata = Metadata::default();
    metadata.set(Owner::Design, "part_number", json!("BR-104")).unwrap();
    let free = BTreeMap::from([("coating".to_string(), "zinc".to_string())]);
    let bracket = Component {
        name: "Bracket",
        metadata: &metadata,
        properties: Some(&free),
        name_split: None,
        material: Some("Steel"),
        mass: Some("2.4 kg"),
        sheet_metal: None,
    };
    let params = params();
    let v = values(&d, Documented::Present(bracket), Some(&params));
    let rows = info_rows(&v);
    let row = |token: &str| rows.iter().find(|r| r.token == token).unwrap_or_else(|| panic!("no row {token}"));
    let has = |group: InfoGroup, token: &str, value: &str| {
        let r = row(token);
        assert_eq!((r.group, r.value.as_str()), (group, value), "{token}");
    };
    has(InfoGroup::Design, "{component.part_number}", "BR-104");
    has(InfoGroup::Design, "{component.name}", "Bracket");
    has(InfoGroup::Design, "{component.material}", "Steel");
    has(InfoGroup::Design, "{component.description}", "");
    has(InfoGroup::Design, "{component.properties.coating}", "zinc");
    has(InfoGroup::Drawing, "{drawing.organization}", "Tangency Labs");
    has(InfoGroup::Drawing, "{drawing.properties.description}", "Bracket, left hand");
    assert!(rows.iter().all(|r| r.token != "{drawing.properties.organization}"), "shown once, as {{drawing.organization}}");
    has(InfoGroup::Sheet, "{sheet.number}", "1");
    has(InfoGroup::Sheet, "{sheet.count}", "1");
    has(InfoGroup::Revision, "{revision.revision}", "");
    has(InfoGroup::Parameter(ParamGroup::User), "{parameter.Width}", "40 mm");
    has(InfoGroup::Parameter(ParamGroup::User), "{parameter.Broken}", "");
    has(InfoGroup::Parameter(ParamGroup::Sketch), "{parameter.d1}", "12.5 mm");
    has(InfoGroup::Parameter(ParamGroup::Feature), "{parameter.Taper}", "30°");
    assert!(rows.iter().all(|r| !r.token.contains("sheet_rule")), "no sheet metal: its fields aren't offered");
    // Groups come in their order, each row once.
    let groups: Vec<InfoGroup> = rows.iter().map(|r| r.group).collect();
    assert!(groups.is_sorted(), "{groups:?}");
    let tokens: BTreeSet<&str> = rows.iter().map(|r| r.token.as_str()).collect();
    assert_eq!(tokens.len(), rows.len(), "each field once");
    // Each row reads what its field shows on paper.
    for r in &rows {
        let (source, key) = parse_field_token(&r.token).unwrap_or_else(|| panic!("{} is a field", r.token));
        let paper = v.text(&Content(vec![field(source, &key)]));
        assert_eq!(if paper == MISSING { "" } else { paper.as_str() }, r.value, "{}", r.token);
    }
    // A sheet that documents nothing offers no component fields; no parameters, no parameter rows.
    let bare = info_rows(&values(&d, Documented::Nothing, None));
    assert!(bare.iter().all(|r| !matches!(r.group, InfoGroup::Design | InfoGroup::Parameter(_))), "{bare:?}");
    assert!(bare.iter().any(|r| r.token == "{sheet.number}"));
}

/// A parameter renamed in the design: as every formula that names it follows the rename, so does a
/// parameter field in a drawing the design holds (a note's, a title block cell's, a symbol's text),
/// and the rename counts each. A field of another source with that key, and a drawing that names
/// another parameter, are left alone.
#[test]
fn a_renamed_parameter_is_followed_by_the_fields_of_the_designs_drawings() {
    let mut doc = crate::Document::new("Bracket");
    doc.set_param("Width", "40 mm", None, None).unwrap();
    doc.set_param("Height", "20 mm", None, None).unwrap();
    let mut d = drawing();
    let mut ids = IdSource::seeded(27222);
    let sheet = d.sheets[0].id;
    let block = Arc::make_mut(&mut d.sheets[0]).title_block.as_mut().unwrap();
    let cell = block.cells.iter_mut().find_map(|cell| if let CellKind::Text(text) = &mut cell.kind { Some(text) } else { None }).unwrap();
    cell.content = Content(vec![Part::Text("W ".into()), field(Source::Parameter, "Width")]);
    // Typed over a cell, styled.
    let styled = |name: &str| {
        let style = solidcraft_sketch::RunStyle { bold: true, ..Default::default() };
        let run = solidcraft_sketch::Run { content: field(Source::Parameter, name), style };
        let paragraph = solidcraft_sketch::Paragraph { runs: vec![run], align: None, list: Default::default(), indent: 0, line_spacing: 1.0 };
        crate::drawing::rich_content::RichContent::new(solidcraft_sketch::Rich { paragraphs: vec![paragraph] })
    };
    Arc::make_mut(&mut d.sheets[0]).type_over("title", Some(styled("Width")));
    let note = d.allocate_id(&mut ids).unwrap();
    d.notes.add([Arc::new(Note {
        id: note,
        anchor: Anchor::Sheet(sheet),
        at: [40.0, 25.0],
        content: Content(vec![
            field(Source::Parameter, "Width"),
            Part::Text(" by ".into()),
            field(Source::Parameter, "Height"),
            field(Source::Drawing, "properties.Width"),
        ])
        .into(),
        cap_mm: None,
        wrap_mm: None,
        align: None,
        branches: Vec::new(),
        hardware: None,
        format: false,
        line_breaks: Default::default(),
    })]);
    d.validate().unwrap();
    doc.drawings = vec![Arc::new(d)];
    let updated = doc.rename_param("Width", "Breadth").unwrap();
    let d = &doc.drawings[0];
    let block = d.sheets[0].title_block.as_ref().unwrap();
    let cell = block.cells.iter().find_map(|cell| if let CellKind::Text(text) = &cell.kind { Some(text) } else { None }).unwrap();
    assert_eq!(cell.content.0[1], field(Source::Parameter, "Breadth"));
    assert_eq!(d.sheets[0].title_block_content["title"], styled("Breadth"));
    let content = d.notes.by_id(note).unwrap().content.parts().0;
    assert_eq!(content[0], field(Source::Parameter, "Breadth"));
    assert_eq!(content[2], field(Source::Parameter, "Height"), "another parameter is left alone");
    assert_eq!(content[3], field(Source::Drawing, "properties.Width"), "another source's key is left alone");
    assert!(updated >= 2, "the two fields count among the references updated: {updated}");
    d.validate().unwrap();
}

/// A design's parameter rows as their fields read them: a length in its unit, an angle in degrees, a
/// number with no unit as the number, a text parameter its text; each user parameter in the user
/// group.
#[test]
fn a_parameter_row_reads_as_its_field_shows_it() {
    let mut doc = crate::Document::new("Bracket");
    doc.set_param("Width", "40 mm", None, None).unwrap();
    doc.set_param("Taper", "30 deg", None, None).unwrap();
    doc.set_param("Count", "3", Some(""), None).unwrap();
    doc.set_param("Code", "STRIP", Some("text"), None).unwrap();
    let fields: Vec<ParamField> = doc.param_rows().iter().map(ParamField::of).collect();
    let shown = |name: &str| fields.iter().find(|p| p.name == name).map(|p| (p.shown.clone(), p.group));
    assert_eq!(shown("Width"), Some((Some("40 mm".into()), ParamGroup::User)));
    assert_eq!(shown("Taper"), Some((Some("30°".into()), ParamGroup::User)));
    assert_eq!(shown("Count"), Some((Some("3".into()), ParamGroup::User)));
    assert_eq!(shown("Code"), Some((Some("STRIP".into()), ParamGroup::User)));
}
