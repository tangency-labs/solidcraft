use solidcraft_derive::json;

use super::*;
use crate::schema::ParamCheck;
use crate::schema::tests::{assert_keys, conforms, session_at};

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

/// What the command says, which must fit its schema and leave the design as it was.
fn read_all(s: &mut Session) -> StandardsResult {
    let (saved, undo, revision) = (s.doc.to_json(), s.undo.len(), s.revision);
    let reply = run(s, STANDARDS, json!({}));
    assert_eq!((s.doc.to_json(), s.undo.len(), s.revision), (saved, undo, revision), "reading the standards changed the design");
    let schema = serde_json::to_value(output_schema_for::<StandardsResult>()).unwrap();
    assert!(conforms(&schema, &schema, &reply), "{reply}");
    serde_json::from_value(reply).unwrap()
}

/// The rows of `area` as (value, edition, source, component).
fn rows(r: &StandardsResult, area: StandardArea) -> Vec<(Option<&str>, Option<&str>, StandardSource, Option<u64>)> {
    r.standards.iter().filter(|s| s.area == area).map(|s| (s.value.as_deref(), s.edition.as_deref(), s.source, s.component)).collect()
}

fn kinds(r: &StandardsResult) -> Vec<StandardFindingKind> {
    r.findings.iter().map(|f| f.kind).collect()
}

const ISO: Option<&str> = Some("ISO 1101:2017, ISO 5459:2024");
const ASME: Option<&str> = Some("ASME Y14.5-2018");

/// A box with datum A on its bottom face, in the design's units.
fn box_with_a_datum(units: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": units}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].clone();
    let bottom = s.model.state().body("Box").unwrap().mesh().bbox().unwrap();
    let middle = [(bottom.min.x + bottom.max.x) / 2.0, (bottom.min.y + bottom.max.y) / 2.0, bottom.min.z];
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": middle}, "at": [0, -10]}));
    s
}

/// An inch design reads its model by ASME, its drawing on A3 by ISO (#40774): each says why, and
/// the difference is found only because the model has a datum. In millimetres they agree.
#[test]
fn an_inch_design_with_an_a3_drawing_says_that_the_two_differ() {
    let mut s = box_with_a_datum("in");
    run(&mut s, "drawing.create", json!({}));
    let r = read_all(&mut s);
    assert_eq!(rows(&r, StandardArea::ModelTolerances), [(Some("asme"), ASME, StandardSource::Units, None)]);
    assert_eq!(rows(&r, StandardArea::DrawingTolerances), [(Some("iso"), ISO, StandardSource::Paper, None)]);
    assert_eq!(rows(&r, StandardArea::DrawingNumbers)[0].2, StandardSource::Paper);
    assert_eq!(rows(&r, StandardArea::WeldSymbols), [(None, None, StandardSource::Preference, None)]);
    assert_eq!(rows(&r, StandardArea::WeldLimits), [], "a design without welds has no limits to name");
    assert_eq!(kinds(&r), [StandardFindingKind::DrawingDiffersFromModel], "{r:?}");
    let f = &r.findings[0];
    assert_eq!((f.value.as_str(), f.against.as_str(), f.components.as_slice()), ("iso", "asme", [0].as_slice()));
    assert_eq!(Some(&f.drawing), r.standards.iter().find_map(|s| s.drawing.as_ref()), "the finding names the drawing its rows name");
    // What it says to do makes the two match: the drawing's numbers follow its tolerances.
    run(&mut s, "drawing.gdt.standard", json!({"standard": f.against}));
    let r = read_all(&mut s);
    assert_eq!(rows(&r, StandardArea::DrawingTolerances), [(Some("asme"), ASME, StandardSource::Chosen, None)]);
    assert_eq!(rows(&r, StandardArea::DrawingNumbers), [(Some("asme_y14_5"), ASME, StandardSource::Tolerances, None)]);
    assert_eq!(kinds(&r), []);

    let mut s = box_with_a_datum("mm");
    run(&mut s, "drawing.create", json!({}));
    assert_eq!(kinds(&read_all(&mut s)), []);
    // An inch model without a dimension, a datum or a frame has nothing the drawing could misread.
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "drawing.create", json!({}));
    assert_eq!(kinds(&read_all(&mut s)), []);
}

/// A component with a standard of its own has its own row, the others share the one by the units.
/// A view that draws only one component is compared with that one.
#[test]
fn a_components_own_standard_is_listed_apart() {
    let mut s = box_with_a_datum("mm");
    let created = run(&mut s, "component.create", json!({"name": "Plate"}));
    let plate = created["component"].as_u64().unwrap();
    let occurrence = s.doc.occurrences.iter().find(|o| o.component == plate).unwrap().id;
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "annotation.standard", json!({"component": 0, "standard": "asme"}));
    let r = read_all(&mut s);
    assert_eq!(
        rows(&r, StandardArea::ModelTolerances),
        [(Some("iso"), ISO, StandardSource::Units, None), (Some("asme"), ASME, StandardSource::Chosen, Some(0))]
    );
    run(&mut s, "drawing.create", json!({}));
    assert_eq!(kinds(&read_all(&mut s)), [StandardFindingKind::DrawingDiffersFromModel], "the drawing draws every component");
    let mut d = (**s.drawing("test").unwrap()).clone();
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    let id = d.allocate_id(&mut ids::IdSource::seeded(40774)).unwrap();
    d.add_views([std::sync::Arc::new(solidcraft_doc::drawing::view::View {
        id,
        sheet,
        kind: solidcraft_doc::drawing::view::ViewKind::Base {
            source,
            view: solidcraft_doc::drawing_view::ViewDirection::Named(solidcraft_geom::drawing_view::NamedView::Front),
        },
        place: solidcraft_doc::drawing::view::ViewPlace::At([100.0, 100.0]),
        settings: solidcraft_doc::drawing_view::ViewOverrides {
            scale: Some("1:1".parse().unwrap()),
            occurrences: Some(std::sync::Arc::from([vec![occurrence]])),
            ..Default::default()
        },
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    s.doc_mut().put_drawing(std::sync::Arc::new(d));
    assert_eq!(kinds(&read_all(&mut s)), [], "the drawing draws only the plate, whose standard is the drawing's");
    // Every component with a choice leaves no component for the row by the units.
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "annotation.standard", json!({"component": plate, "standard": "iso"}));
    let r = read_all(&mut s);
    assert_eq!(
        rows(&r, StandardArea::ModelTolerances),
        [(Some("asme"), ASME, StandardSource::Chosen, Some(0)), (Some("iso"), ISO, StandardSource::Chosen, Some(plate))]
    );
}

/// The design's weld standard is chosen and its limits follow it; a weld whose quality names the
/// aluminium standard has limits of its own, and welds of two standards list each with its welds.
#[test]
fn welds_list_their_symbols_and_the_limits_that_follow() {
    let mut s = Session::default();
    run(&mut s, "weld.standard", json!({"standard": "aws_a2_4_2020"}));
    let r = read_all(&mut s);
    assert_eq!(rows(&r, StandardArea::WeldSymbols), [(Some("aws_a2_4_2020"), Some("AWS A2.4:2020"), StandardSource::Chosen, None)]);
    assert_eq!(rows(&r, StandardArea::WeldLimits), [(Some("aws_d1_1"), Some("AWS D1.1:2025"), StandardSource::Symbols, None)]);

    let mut s = Session::default();
    for n in 0..2 {
        let weld = crate::tests::tee_weld(&mut s, n, json!({"size": {"z": "5 mm"}}));
        run(&mut s, "weld.create", weld);
    }
    let welds: Vec<u64> = s.doc.welds.iter().map(|w| w.id).collect();
    let r = read_all(&mut s);
    assert_eq!(rows(&r, StandardArea::WeldSymbols), [(Some("iso2553_2019_a"), Some("ISO 2553:2019"), StandardSource::Chosen, None)]);
    assert_eq!(rows(&r, StandardArea::WeldLimits), [(Some("iso5817"), Some("ISO 5817:2023"), StandardSource::Symbols, None)]);
    assert!(r.standards.iter().all(|s| s.welds.is_empty()), "one standard applies to every weld: {r:?}");
    // As an older design may hold them: one weld of another standard, one with aluminium limits.
    s.doc_mut().welds[0].settings.symbol_standard = "aws_a2_4_2020".into();
    s.doc_mut().welds[1].settings.quality = Some("iso10042-B".into());
    let r = read_all(&mut s);
    let listed = |area| r.standards.iter().filter(|s| s.area == area).map(|s| (s.value.clone().unwrap(), s.source, s.welds.clone())).collect::<Vec<_>>();
    assert_eq!(
        listed(StandardArea::WeldSymbols),
        [
            ("aws_a2_4_2020".into(), StandardSource::Chosen, vec![welds[0]]),
            ("iso2553_2019_a".into(), StandardSource::Chosen, vec![welds[1]])
        ]
    );
    assert_eq!(
        listed(StandardArea::WeldLimits),
        [("aws_d1_1".into(), StandardSource::Symbols, vec![welds[0]]), ("iso10042".into(), StandardSource::Chosen, vec![welds[1]])]
    );
}

/// A drawing's own profile is chosen, and found when it writes numbers by another standard than
/// the drawing's tolerances. A profile of the shop's own, or one a newer SolidCraft saved, isn't
/// compared.
#[test]
fn a_drawings_numbers_are_compared_with_its_tolerances() {
    let mut s = Session::default();
    run(&mut s, "drawing.create", json!({}));
    run(&mut s, "drawing.set", json!({"profile": "asme_y14_5", "projection": "third"}));
    let r = read_all(&mut s);
    assert_eq!(rows(&r, StandardArea::DrawingNumbers), [(Some("asme_y14_5"), ASME, StandardSource::Chosen, None)]);
    assert_eq!(rows(&r, StandardArea::DrawingProjection), [(Some("third"), None, StandardSource::Chosen, None)]);
    assert_eq!(rows(&r, StandardArea::DrawingWeldSymbols), [], "a drawing without weld symbols has no row for them");
    assert_eq!(kinds(&r), [StandardFindingKind::NumbersDifferFromTolerances]);
    assert_eq!((r.findings[0].value.as_str(), r.findings[0].against.as_str()), ("asme_y14_5", "iso"));
    let mut own = serde_json::to_value(s.drawing("test").unwrap().drafting_profile()).unwrap();
    own["id"] = json!("shop");
    own["edition"] = json!("");
    run(&mut s, "drawing.set", json!({"profile": own}));
    let r = read_all(&mut s);
    assert_eq!(rows(&r, StandardArea::DrawingNumbers), [(Some("shop"), None, StandardSource::Chosen, None)]);
    assert_eq!(kinds(&r), []);
}

/// It takes no parameters: an unknown one is refused when they are checked, ignored when not.
#[test]
fn it_takes_no_parameters() {
    assert_keys(crate::schema::input_schema_for::<StandardsParams>(), &[]);
    let mut strict = session_at(ParamCheck::Strict);
    assert!(strict.execute(STANDARDS, &json!({"component": 0})).is_err());
    let mut warned = session_at(ParamCheck::Warn);
    assert!(run(&mut warned, STANDARDS, json!({})).get("param_warnings").is_none());
}
