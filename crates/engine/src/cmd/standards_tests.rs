use solidcraft_derive::json;

use super::*;
use crate::schema::ParamCheck;
use crate::schema::standards::{AreaOutcome, DesignArea, DesignStandardInUse, StandardChange};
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

/// An unknown parameter is refused when they are checked, ignored when not. `keep` and `dry_run` are
/// about a switch, so they need the standard to switch to.
#[test]
fn it_takes_a_standard_to_switch_to() {
    assert_keys(crate::schema::input_schema_for::<StandardsParams>(), &["dry_run", "keep", "standard"]);
    let mut strict = session_at(ParamCheck::Strict);
    for wrong in [
        json!({"component": 0}),
        json!({"standard": "jis"}),
        json!({"standard": "iso", "keep": ["units"]}),
        json!({"dry_run": true}),
        json!({"keep": ["drawings"]}),
    ] {
        assert!(strict.execute(STANDARDS, &wrong).is_err(), "{wrong}");
        assert!(strict.undo.is_empty() && strict.doc.design_standard.is_none());
    }
    let mut warned = session_at(ParamCheck::Warn);
    assert!(run(&mut warned, STANDARDS, json!({})).get("param_warnings").is_none());
    // A preview reads and a switch changes, which is what a host asks before it runs one.
    use crate::control_pending::command_effect;
    use solidcraft_control::Effect;
    assert_eq!(command_effect(STANDARDS, &json!({})), Effect::ReadsOnly);
    assert_eq!(command_effect(STANDARDS, &json!({"standard": "iso", "dry_run": true})), Effect::ReadsOnly);
    assert_eq!(command_effect(STANDARDS, &json!({"standard": "iso"})), Effect::Changes);
}

/// Switch, or with `dry_run` ask what it would do. The reply must fit its schema.
fn switch(s: &mut Session, params: Value) -> StandardsResult {
    let reply = run(s, STANDARDS, params);
    let schema = serde_json::to_value(output_schema_for::<StandardsResult>()).unwrap();
    assert!(conforms(&schema, &schema, &reply), "{reply}");
    let reply: StandardsResult = serde_json::from_value(reply).unwrap();
    assert!(reply.standards.is_empty() && reply.findings.is_empty());
    assert!(s.doc.shares_design_standard(), "every drawing has the design's standard");
    reply
}

fn changed(r: &StandardsResult, area: DesignArea) -> &StandardChange {
    r.changes.iter().find(|c| c.area == area).unwrap()
}

fn outcomes(r: &StandardsResult) -> Vec<(DesignArea, AreaOutcome)> {
    r.changes.iter().map(|c| (c.area, c.outcome)).collect()
}

/// A design in millimetres whose model and drawing each have a datum and a frame, on a size
/// dimension, that ASME has no form for. The drawing is left open.
fn iso_design() -> Session {
    use solidcraft_geom::gdt::Characteristic;
    let mut s = box_with_a_datum("mm");
    let plane = s.doc.annotations.planes[0].id;
    let flat = json!({"plane": plane, "controls": {"face": [40, 20, 30]}, "at": [0, 40], "characteristic": "parallelism", "tolerance_mm": 0.1,
        "datums": [{"letters": "A"}]});
    run(&mut s, "annotation.frame.add", flat);
    let frame = &mut s.doc_mut().annotations.planes[0].frames[0];
    frame.controls = solidcraft_doc::annotations::ModelControls::Dimension { constraint: "width".into() };
    frame.characteristic = Characteristic::Symmetry;

    let state = s.model.state();
    let mesh = state.body("Box").unwrap().mesh();
    let top = mesh.edges.iter().position(|line| line.iter().all(|p| p.y.abs() < 1e-9 && (p.z - 30.0).abs() < 1e-9)).unwrap();
    run(&mut s, "drawing.create", json!({"name": "Sheet A"}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let view = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "scale": "1:1", "position_mm": [200, 150]}))["view"].clone();
    let edge = json!({"edge": {"body": "Box", "index": top}});
    run(&mut s, "drawing.gdt.datum.add", json!({"view": view, "controls": edge, "at": [0, 30]}));
    let length = json!({"length": {"edge": {"body": "Box", "index": top}, "direction": "horizontal"}});
    let dimension = run(&mut s, "drawing.dimension.add", json!({"view": view, "kind": length, "line_through_mm": [0, 30]}))["dimension"].clone();
    let symmetry = json!({"view": view, "controls": {"dimension": dimension}, "at": [20, 20], "characteristic": "symmetry", "tolerance_mm": 0.1,
        "datums": [{"letters": "A"}]});
    run(&mut s, "drawing.gdt.frame.add", symmetry);
    s
}

/// The whole design follows ASME in one step (#40777): the preview says the same as the switch and
/// changes nothing, no value is converted, what ASME has no form for is named and stays, and Undo
/// brings all of it back. Automatic afterwards gives the file as it was before, byte for byte.
#[test]
fn a_switch_does_what_its_preview_says_in_one_undo_step() {
    let mut s = iso_design();
    let (file, undo) = (s.doc.to_json(), s.undo.len());
    let preview = switch(&mut s, json!({"standard": "asme", "dry_run": true}));
    assert_eq!((s.doc.to_json(), s.undo.len()), (file.clone(), undo), "a preview changes nothing");

    let real = switch(&mut s, json!({"standard": "asme"}));
    assert_eq!((preview.dry_run, real.dry_run), (true, false));
    assert_eq!((&preview.changes, &preview.design_standard), (&real.changes, &real.design_standard), "the preview names what the switch does");
    assert_eq!(s.undo.len(), undo + 1, "one step");
    assert_eq!(real.design_standard, DesignStandardInUse { id: "asme".into(), known: true, unreadable: Vec::new() });
    use AreaOutcome::Changed;
    assert_eq!(
        outcomes(&real),
        [
            (DesignArea::ModelTolerances, Changed),
            (DesignArea::Drawings, Changed),
            (DesignArea::WeldSymbols, Changed),
            (DesignArea::FirstChoice, Changed)
        ]
    );
    let model = changed(&real, DesignArea::ModelTolerances);
    assert_eq!((model.before.as_deref(), model.after.as_deref(), model.tolerances), (ISO, ASME, 2), "a datum and a frame");
    let frame = s.doc.annotations.planes[0].frames[0].id;
    assert_eq!(model.needs_attention.iter().map(|a| a.frame).collect::<Vec<_>>(), [Some(frame)], "{model:?}");
    assert!(model.needs_attention[0].why.contains("ASME"), "{model:?}");
    let on_sheet = changed(&real, DesignArea::Drawings);
    let d = s.drawing("test").unwrap();
    assert_eq!((on_sheet.drawings.as_slice(), on_sheet.tolerances), ([ids::encode(d.id)].as_slice(), 2));
    let drawn = d.feature_frames.iter().next().unwrap();
    let named = &on_sheet.needs_attention[0];
    assert_eq!((named.drawing.as_ref(), named.drawing_frame.as_ref()), (Some(&ids::encode(d.id)), Some(&ids::encode(drawn.id))));
    assert_eq!((drawn.zone.value_mm, s.doc.annotations.planes[0].frames[0].zone.value_mm), (0.1, 0.1), "no value is converted");
    let first = changed(&real, DesignArea::FirstChoice);
    assert_eq!((first.before.as_deref(), first.after.as_deref()), (Some("metric"), Some("inch")));

    let r = read_all(&mut s);
    use StandardSource::Design;
    assert_eq!(rows(&r, StandardArea::ModelTolerances), [(Some("asme"), ASME, Design, None)]);
    assert_eq!(rows(&r, StandardArea::DrawingTolerances), [(Some("asme"), ASME, Design, None)]);
    assert_eq!(rows(&r, StandardArea::DrawingNumbers), [(Some("asme_y14_5"), ASME, Design, None)]);
    assert_eq!(rows(&r, StandardArea::WeldSymbols), [(Some("aws_a2_4_2020"), Some("AWS A2.4:2020"), Design, None)]);
    assert_eq!(rows(&r, StandardArea::WeldLimits), [(Some("aws_d1_1"), Some("AWS D1.1:2025"), StandardSource::Symbols, None)]);
    assert_eq!(rows(&r, StandardArea::NewFasteners), [(Some("inch"), None, Design, None)]);
    assert_eq!(kinds(&r), []);

    // The same again changes nothing. One Undo takes it all back and Redo gives it again.
    let again = switch(&mut s, json!({"standard": "asme"}));
    assert!(again.changes.iter().all(|c| c.outcome == AreaOutcome::Unchanged), "{again:?}");
    assert_eq!(s.undo.len(), undo + 1);
    let asme = s.doc.to_json();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), file, "one Undo for the model and the drawing");
    assert!(s.doc.shares_design_standard() && s.doc.drawings[0].check_frame(s.doc.drawings[0].feature_frames.iter().next().unwrap()).is_ok());
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), asme);
    assert!(s.doc.shares_design_standard());

    switch(&mut s, json!({"standard": "automatic"}));
    assert_eq!(s.doc.to_json(), file, "Automatic saves nothing");
    // Other units than those it was chosen in don't change it.
    switch(&mut s, json!({"standard": "iso"}));
    run(&mut s, "document.units", json!({"units": "in"}));
    let r = read_all(&mut s);
    assert_eq!(rows(&r, StandardArea::ModelTolerances), [(Some("iso"), ISO, Design, None)]);
    assert_eq!(rows(&r, StandardArea::NewFasteners), [(Some("metric"), None, Design, None)]);
}

/// A step of the drawing taken after the switch is undone in the drawing, and one taken before it
/// too, each without a change to the design's standard.
#[test]
fn a_drawings_own_steps_leave_the_designs_standard_alone() {
    let mut s = iso_design();
    let d = s.drawing("test").unwrap().id;
    switch(&mut s, json!({"standard": "asme"}));
    run(&mut s, "drawing.set", json!({"name": "Renamed"}));
    for _ in 0..2 {
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.shares_design_standard());
        assert_eq!(s.doc.drawing(d).unwrap().gdt_standard_in_use(), Standard::AsmeY14_5_2018);
    }
    assert_eq!(s.doc.drawing(d).unwrap().feature_frames.iter().count(), 0, "the frame added before the switch is undone");
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "drawing.create", json!({"name": "Later"}));
    assert_eq!(s.drawing("test").unwrap().gdt_standard_in_use(), Standard::AsmeY14_5_2018, "a new drawing follows it too");
    assert!(s.doc.shares_design_standard());
}

/// What was chosen for one component or one drawing stays, and an area named in `keep` does.
#[test]
fn own_choices_and_kept_areas_stay() {
    let mut s = iso_design();
    run(&mut s, "drawing.gdt.standard", json!({"standard": "iso"}));
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "annotation.standard", json!({"component": 0, "standard": "iso"}));
    let r = switch(&mut s, json!({"standard": "asme"}));
    assert_eq!(changed(&r, DesignArea::ModelTolerances).outcome, AreaOutcome::Unchanged, "the only component has its own");
    assert_eq!(changed(&r, DesignArea::Drawings).outcome, AreaOutcome::Unchanged);
    let r = read_all(&mut s);
    assert_eq!(rows(&r, StandardArea::ModelTolerances), [(Some("iso"), ISO, StandardSource::Chosen, Some(0))]);
    assert_eq!(rows(&r, StandardArea::DrawingTolerances), [(Some("iso"), ISO, StandardSource::Chosen, None)]);

    let mut s = iso_design();
    let file = s.doc.to_json();
    let keep = json!(["model_tolerances", "drawings", "weld_symbols", "first_choice"]);
    let r = switch(&mut s, json!({"standard": "asme", "keep": keep}));
    assert!(r.changes.iter().all(|c| c.outcome == AreaOutcome::Kept && c.needs_attention.is_empty() && c.before == c.after), "{r:?}");
    let read = |s: &mut Session| {
        let r = read_all(s);
        [StandardArea::ModelTolerances, StandardArea::DrawingTolerances, StandardArea::NewFasteners, StandardArea::WeldSymbols]
            .map(|area| rows(&r, area)[0].0.map(str::to_owned))
    };
    let iso = [Some("iso".to_owned()), Some("iso".to_owned()), Some("metric".to_owned()), None];
    assert_eq!(read(&mut s), iso);
    // What was kept is a choice now: other units don't change it.
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "document.units", json!({"units": "in"}));
    assert_eq!(read(&mut s), iso);
    run(&mut s, "document.units", json!({"units": "mm"}));
    // Back to Automatic, a kept area can stay behind once more; without `keep` nothing is left.
    switch(&mut s, json!({"standard": "asme"}));
    switch(&mut s, json!({"standard": "automatic", "keep": ["drawings"]}));
    assert_eq!(read(&mut s), [Some("iso".to_owned()), Some("asme".to_owned()), Some("metric".to_owned()), None]);
    assert_eq!(read_all(&mut s).design_standard.id, "automatic");
    switch(&mut s, json!({"standard": "automatic"}));
    assert_eq!(s.doc.to_json(), file);
}

/// The welds follow as `weld.standard` has them, in the same undo step. One that has no symbol in
/// the new standard is named and holds back the welds alone.
#[test]
fn welds_follow_or_stay_behind() {
    let mut s = Session::default();
    let deep = crate::tests::tee_weld(&mut s, 0, json!({"size": {"a": "5 mm", "s": "7 mm"}}));
    run(&mut s, "weld.create", deep);
    let file = s.doc.to_json();
    let preview = switch(&mut s, json!({"standard": "asme", "dry_run": true}));
    let r = switch(&mut s, json!({"standard": "asme"}));
    assert_eq!(preview.changes, r.changes);
    let welds = changed(&r, DesignArea::WeldSymbols);
    assert_eq!((welds.outcome, &welds.welds), (AreaOutcome::Refused, &Vec::new()));
    assert_eq!(welds.before.as_deref(), Some("ISO 2553:2019"), "the welds' own, as the design has none");
    let refused = welds.refused.as_ref().unwrap();
    assert_eq!(refused.weld, s.doc.welds[0].id);
    assert!(refused.why.contains("W1 has no symbol under aws_a2_4_2020"), "{}", refused.why);
    assert_eq!(changed(&r, DesignArea::ModelTolerances).outcome, AreaOutcome::Changed, "the rest switches");
    assert_eq!(rows(&read_all(&mut s), StandardArea::WeldSymbols), [(Some("iso2553_2019_a"), Some("ISO 2553:2019"), StandardSource::Chosen, None)]);
    assert!(s.execute("weld.standard", &json!({"standard": "aws_a2_4_2020"})).is_err(), "the command itself still refuses");
    switch(&mut s, json!({"standard": "automatic"}));
    assert_eq!(s.doc.to_json(), file);

    let mut s = Session::default();
    let by_throat = crate::tests::tee_weld(&mut s, 0, json!({"size": {"a": "5 mm"}}));
    run(&mut s, "weld.create", by_throat);
    let (file, undo) = (s.doc.to_json(), s.undo.len());
    let r = switch(&mut s, json!({"standard": "asme"}));
    assert_eq!(changed(&r, DesignArea::WeldSymbols).welds, [s.doc.welds[0].id]);
    let weld = &s.doc.welds[0].settings;
    assert_eq!((weld.symbol_standard.as_str(), weld.size_by_leg, s.doc.weld_standard.as_deref()), ("aws_a2_4_2020", true, Some("aws_a2_4_2020")));
    assert_eq!(s.undo.len(), undo + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), file, "the welds go back with the rest");
}

/// With no weld yet the design's standard gives the first one its symbols, and the design's own weld
/// standard is not touched: Automatic brings it back. `weld.standard` still changes it by itself.
#[test]
fn new_welds_take_the_designs_standard() {
    let mut s = Session::default();
    run(&mut s, "weld.standard", json!({"standard": "iso2553_2019_b"}));
    let file = s.doc.to_json();
    let r = switch(&mut s, json!({"standard": "iso"}));
    assert_eq!(changed(&r, DesignArea::WeldSymbols).outcome, AreaOutcome::Unchanged, "either system is ISO 2553");
    switch(&mut s, json!({"standard": "asme"}));
    assert_eq!((s.doc.weld_standard_in_use(), s.doc.weld_standard.as_deref()), (Some("aws_a2_4_2020"), Some("iso2553_2019_b")));
    switch(&mut s, json!({"standard": "automatic"}));
    assert_eq!(s.doc.to_json(), file);

    switch(&mut s, json!({"standard": "asme"}));
    let mut weld = crate::tests::tee_weld(&mut s, 0, json!({"size": {"z": "6 mm"}}));
    if let Some(settings) = weld.as_object_mut() {
        settings.remove("symbol_standard");
    }
    run(&mut s, "weld.create", weld);
    assert_eq!(s.doc.welds[0].settings.symbol_standard, "aws_a2_4_2020");
    run(&mut s, "weld.standard", json!({"standard": "iso2553_2019_a"}));
    assert_eq!((s.doc.weld_standard_in_use(), s.doc.welds[0].settings.symbol_standard.as_str()), (Some("iso2553_2019_a"), "iso2553_2019_a"));
    assert_eq!(rows(&read_all(&mut s), StandardArea::WeldSymbols)[0].2, StandardSource::Chosen);
}

/// A standard that a newer SolidCraft saved is listed by its name, not as ISO, and stays in the
/// file until a person chooses another.
#[test]
fn a_newer_standard_is_listed_by_its_name() {
    let mut s = iso_design();
    let record = serde_json::json!({"id": "jis", "revision": 2, "areas": {
        "model_tolerances": "jis_b_0021", "drawing_tolerances": "jis_b_0021", "drawing_numbers": {"id": "jis_z_8317", "version": 1},
        "weld_symbols": "jis_z_3021", "first_choice": "jis", "surface_texture": "jis_b_0031"}});
    let doc = s.doc_mut();
    doc.design_standard = Some(serde_json::from_value(record.clone()).unwrap());
    doc.share_design_standard();
    let r = read_all(&mut s);
    assert_eq!((r.design_standard.id.as_str(), r.design_standard.known), ("jis", false));
    assert_eq!(
        r.design_standard.unreadable,
        ["model_tolerances", "drawing_tolerances", "drawing_numbers", "weld_symbols", "first_choice", "surface_texture"]
    );
    use StandardArea::{DrawingNumbers, DrawingTolerances, ModelTolerances, NewFasteners, WeldSymbols};
    for (area, name) in [
        (ModelTolerances, "jis_b_0021"),
        (DrawingTolerances, "jis_b_0021"),
        (DrawingNumbers, "jis_z_8317"),
        (WeldSymbols, "jis_z_3021"),
        (NewFasteners, "jis"),
    ] {
        assert_eq!(rows(&r, area), [(Some(name), None, StandardSource::Design, None)]);
    }
    assert_eq!(serde_json::to_value(&s.doc.design_standard).unwrap(), record);
    switch(&mut s, json!({"standard": "iso"}));
    assert_eq!(read_all(&mut s).design_standard, DesignStandardInUse { id: "iso".into(), known: true, unreadable: Vec::new() });
}
