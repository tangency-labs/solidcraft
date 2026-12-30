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
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -10]}));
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
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30}));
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

/// The design's own box, and a component "Plate" with one body, whose datum reads by ASME while a new
/// drawing reads by ISO: the session, the component and its occurrence.
fn box_and_an_asme_plate() -> (Session, u64, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 5, "corner": [0, 0, 50], "body_name": "Sheet"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"component": plate, "on": {"view": "front"}}))["plane"].clone();
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 20, 50]}, "at": [0, -10]}));
    run(&mut s, "annotation.standard", json!({"component": plate, "standard": "asme"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let occurrence = s.doc.occurrences.iter().find(|o| o.component == plate).unwrap().id;
    (s, plate, occurrence)
}

/// A component that the drawing's views leave out isn't compared with the drawing: hidden with its
/// occurrence, body by body, in the browser for a view that follows it, or not the one a flat or a
/// chosen source draws. Each view here draws the design's own box, which reads as the drawing does.
#[test]
fn a_component_the_views_leave_out_is_not_compared() {
    let (mut s, plate, occurrence) = box_and_an_asme_plate();
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let view = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "scale": "1:2", "position_mm": [150, 150]}))["view"].clone();
    let mut differs = |set: Value| {
        run(&mut s, "drawing.view.edit", json!({"view": view, "set": set}));
        let r = read_all(&mut s);
        r.findings.iter().map(|f| f.components.clone()).collect::<Vec<_>>()
    };
    let compared = [vec![plate]];
    let body = json!([{"path": [occurrence], "body": "Sheet"}]);
    assert_eq!(differs(json!({"scale": "1:1"})), compared, "a view that leaves nothing out draws the plate");
    assert!(differs(json!({"hide": [[occurrence]]})).is_empty(), "its occurrence is hidden");
    assert!(differs(json!({"hide": null, "hide_bodies": body})).is_empty(), "its only body is hidden");
    assert!(differs(json!({"source": {"occurrences": [[], [occurrence]]}})).is_empty(), "chosen and hidden is hidden");
    assert_eq!(differs(json!({"hide_bodies": null})), compared, "chosen");
    assert!(differs(json!({"source": {"occurrences": [[]]}})).is_empty(), "only the design's own bodies are chosen");
    assert_eq!(differs(json!({"source": null, "shows": "design"})), compared, "the browser shows the plate");
    run(&mut s, "browser.visibility", json!({"paths": [[occurrence]], "visible": false}));
    assert_eq!(kinds(&read_all(&mut s)), [], "the browser hides the plate, and the view follows it");
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"shows": "all"}}));
    assert_eq!(kinds(&read_all(&mut s)), [StandardFindingKind::DrawingDiffersFromModel], "this view draws what the browser hides");
}

/// A view that keeps a row of the configuration table is compared with the parts that row builds,
/// whichever row the design is in: not with a component the row suppresses, by its occurrence or by
/// the feature that makes its only body, and with one that only the design's own row suppresses.
#[test]
fn a_view_of_a_configuration_is_compared_with_that_configurations_parts() {
    let (mut s, plate, occurrence) = box_and_an_asme_plate();
    let feature = s.doc.features.iter().find(|f| f.component == plate).unwrap().name.clone();
    run(&mut s, "config.configure", json!({"occurrences": [occurrence], "features": [feature]}));
    run(&mut s, "config.row", json!({"name": "No plate", "from": "Default", "values": {format!("suppress_occurrence:{occurrence}"): true}}));
    run(&mut s, "config.row", json!({"name": "No sheet", "from": "Default", "values": {format!("suppress:{feature}"): true}}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let view = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "scale": "1:1", "position_mm": [150, 150]}))["view"].clone();
    let drawing = s.open_drawing;
    for (design, drawn, compared) in [
        ("Default", "active", true),
        ("Default", "Default", true),
        ("Default", "No plate", false),
        ("Default", "No sheet", false),
        ("No plate", "active", false),
        ("No plate", "Default", true),
        ("No sheet", "active", false),
        ("No sheet", "Default", true),
    ] {
        s.open_drawing = None;
        run(&mut s, "config.activate", json!({"row": design}));
        s.open_drawing = drawing;
        run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"configuration": drawn}}));
        let found: Vec<_> = read_all(&mut s).findings.iter().map(|f| f.components.clone()).collect();
        assert_eq!(found, if compared { vec![vec![plate]] } else { vec![] }, "the design is in {design}, the view draws {drawn}");
    }
}

/// A view that draws other positions over its own is compared with the parts of each: a study step
/// can switch the configuration, so an overlay can draw a component that the view's own position
/// doesn't. What the view leaves out stays out of its overlays, and a view with nothing of its own to
/// draw is a placeholder without them.
#[test]
fn a_views_overlays_are_compared_with_the_parts_they_draw() {
    let (mut s, plate, occurrence) = box_and_an_asme_plate();
    run(&mut s, "config.configure", json!({"occurrences": [occurrence]}));
    run(&mut s, "config.row", json!({"name": "No plate", "from": "Default", "values": {format!("suppress_occurrence:{occurrence}"): true}}));
    run(&mut s, "motion.study", json!({"name": "With", "steps": 10, "configs": [{"step": 0, "config": "Default"}]}));
    run(&mut s, "motion.study", json!({"name": "Without", "steps": 10, "configs": [{"step": 0, "config": "No plate"}]}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let view = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "scale": "1:1", "position_mm": [150, 150]}))["view"].clone();
    let drawing = s.open_drawing;
    let (with, without) = (json!({"study": "With", "step": 5}), json!({"study": "Without", "step": 5}));
    for (design, set, compared) in [
        ("No plate", json!({"overlays": []}), false),
        ("No plate", json!({"overlays": ["designed", without]}), false),
        ("No plate", json!({"overlays": [without, with]}), true),
        ("No plate", json!({"overlays": [with], "hide": [[occurrence]]}), false),
        ("No plate", json!({"overlays": [with], "source": {"occurrences": [[occurrence]]}}), false),
        ("Default", json!({"pose": without}), false),
        ("Default", json!({"pose": without, "overlays": ["designed"]}), true),
        ("Default", json!({"configuration": "No plate", "overlays": ["designed"]}), false),
        ("Default", json!({"configuration": "No plate", "overlays": [with]}), true),
    ] {
        s.open_drawing = None;
        run(&mut s, "config.activate", json!({"row": "Default"}));
        s.open_drawing = drawing;
        run(
            &mut s,
            "drawing.view.edit",
            json!({"view": view, "set": {"overlays": null, "hide": null, "source": null, "pose": null, "configuration": null}}),
        );
        run(&mut s, "drawing.view.edit", json!({"view": view, "set": set}));
        s.open_drawing = None;
        run(&mut s, "config.activate", json!({"row": design}));
        let found: Vec<_> = read_all(&mut s).findings.iter().map(|f| f.components.clone()).collect();
        assert_eq!(found, if compared { vec![vec![plate]] } else { vec![] }, "the design is in {design}, the view draws {set}");
    }
}

/// A drawing whose weld symbols are drawn to another standard than the design's welds names each of
/// them, and what the finding says to do makes them match: a system of ISO 2553 is each symbol's own
/// choice, AWS or ISO the drawing's profile.
#[test]
fn a_drawings_weld_symbols_are_compared_with_the_welds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "weld.standard", json!({"standard": "iso2553_2019_b"}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let view = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "scale": "1:1", "position_mm": [200, 150]}))["view"].clone();
    let fillet = json!({"arrow_side": {"kind": "fillet", "size": {"kind": "leg", "mm": 5}, "length_mm": null, "intermittent": null, "contour": null},
        "other_side": null, "all_round": false, "field": false, "tail": null});
    let mut add = |system_b: bool, at: [f64; 2]| {
        let weld = json!({"view": view, "controls": {"edge": {"body": "Box", "index": 0}}, "at": at, "weld": fillet, "system_b": system_b});
        run(&mut s, "drawing.manual_weld.add", weld)["weld"].as_str().unwrap().to_owned()
    };
    let (first, right, second) = (add(false, [10.0, 25.0]), add(true, [20.0, 25.0]), add(false, [30.0, 25.0]));
    let sorted = |ids: &[&String]| ids.iter().map(|id| (*id).clone()).collect::<BTreeSet<_>>();
    let differs = |s: &mut Session| {
        let r = read_all(s);
        let found = r.findings.iter().filter(|f| f.kind == StandardFindingKind::WeldSymbolsDifferFromModel);
        found.map(|f| (f.value.clone(), f.weld_symbols.iter().cloned().collect::<BTreeSet<_>>(), f.fix.clone())).collect::<Vec<_>>()
    };
    let found = differs(&mut s);
    let [(value, symbols, fix)] = found.as_slice() else { panic!("{found:?}") };
    assert_eq!((value.as_str(), symbols), ("iso2553_2019_a", &sorted(&[&first, &second])), "the one drawn by system B matches");
    assert!(fix.contains("drawing.manual_weld.edit {weld, set: {system_b: true}} for each of weld_symbols"), "{fix}");
    for weld in symbols {
        run(&mut s, "drawing.manual_weld.edit", json!({"weld": weld, "set": {"system_b": true}}));
    }
    assert_eq!(differs(&mut s), []);

    run(&mut s, "drawing.set", json!({"profile": "asme_y14_5"}));
    let found = differs(&mut s);
    let [(value, symbols, fix)] = found.as_slice() else { panic!("{found:?}") };
    assert_eq!((value.as_str(), symbols), ("aws_a2_4_2020", &sorted(&[&first, &right, &second])));
    assert!(fix.contains("drawing.set {profile} with an ISO profile, such as iso_decimal_point, then run"), "{fix}");
    run(&mut s, "drawing.set", json!({"profile": "iso_decimal_point"}));
    assert_eq!(differs(&mut s), []);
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
    s.doc_mut().welds[1].settings.quality = Some("ISO 10042-B".into());
    let r = read_all(&mut s);
    let listed =
        |area| r.standards.iter().filter(|s| s.area == area).map(|s| (s.value.clone().unwrap(), s.source, s.welds.clone())).collect::<Vec<_>>();
    assert_eq!(
        listed(StandardArea::WeldSymbols),
        [("aws_a2_4_2020".into(), StandardSource::Chosen, vec![welds[0]]), ("iso2553_2019_a".into(), StandardSource::Chosen, vec![welds[1]])]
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
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30}));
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

/// What new parts are offered first (#40774): the unit system of the standard parts follows the
/// design's units, threads are ISO metric in every design, and sheet metal takes the design's rule,
/// or the built-in one, whose thickness is the same in every unit.
#[test]
fn new_parts_list_what_their_tools_start_on() {
    use StandardArea::{NewFasteners, NewSheetThickness, NewThreads};
    let sheet = |r: &StandardsResult| r.standards.iter().find(|s| s.area == NewSheetThickness).and_then(|s| s.rule.clone());
    for (units, system) in [("mm", "metric"), ("cm", "metric"), ("m", "metric"), ("in", "inch"), ("ft", "inch")] {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": units}));
        let r = read_all(&mut s);
        assert_eq!(rows(&r, NewFasteners), [(Some(system), None, StandardSource::Units, None)], "{units}");
        assert_eq!(rows(&r, NewThreads), [(Some("iso_metric_coarse"), None, StandardSource::Fixed, None)], "{units}");
        assert_eq!(rows(&r, NewSheetThickness), [(Some("2.5 mm"), None, StandardSource::BuiltIn, None)], "{units}");
        assert_eq!(sheet(&r).as_deref(), Some("Steel (mm)"));
        assert!(run(&mut s, "parts.library", json!({}))["families"].as_array().unwrap().iter().any(|f| f["system"] == system));
    }
    // The rule new sheet metal takes is the active one, and the first where none is.
    let mut s = box_with_a_datum("in");
    run(&mut s, "sheet.manage_rules", json!({"name": "Thin", "thickness": "0.06 in", "bend_radius": "0.06 in"}));
    run(&mut s, "sheet.manage_rules", json!({"name": "Thick", "thickness": "0.125 in", "bend_radius": "0.125 in", "active": true}));
    run(&mut s, "drawing.create", json!({}));
    let r = read_all(&mut s);
    assert_eq!((rows(&r, NewSheetThickness), sheet(&r).as_deref()), (vec![(Some("0.125 in"), None, StandardSource::Chosen, None)], Some("Thick")));
    assert_eq!(s.doc.sheet_rule(None).name, "Thick");
    // They come last, after the drawings, and none has a finding.
    let last: Vec<_> = r.standards.iter().rev().take(3).map(|s| (s.area, s.drawing.is_none())).collect();
    assert_eq!(last, [(NewSheetThickness, true), (NewThreads, true), (NewFasteners, true)]);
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
