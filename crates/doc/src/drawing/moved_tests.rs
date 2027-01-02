//! What follows a moved part in a drawing (#41888): every kind of reference, and nothing at all is
//! looked at when nothing moved. The commands, and where the dimensions then stand on the sheet, are
//! tested in the engine (`drawing_balloon_tests.rs`).

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use solidcraft_feature_weld::symbol_drawing::Weld;
use solidcraft_geom::cell::{Content, Part};
use solidcraft_geom::drawing_sheet::{Orientation, PaperSize, Sheet};
use solidcraft_geom::drawing_view::NamedView;
use solidcraft_geom::gdt::{Characteristic, Zone, ZoneShape};

use super::*;
use crate::drawing::balloon::Balloon;
use crate::drawing::centre_circle::CentreCircle;
use crate::drawing::centre_line::{CentreLine, LineEnds};
use crate::drawing::centre_mark::CentreMark;
use crate::drawing::dimension::{Dimension, ModelEdge, ModelFace, ModelPoint};
use crate::drawing::gdt::{AxisPick, Controls, DatumFeature, FeatureFrame};
use crate::drawing::note::{Anchor, Branch, Note};
use crate::drawing::symbol::PlacedSymbol;
use crate::drawing::view::{AutoMarks, View, ViewKind, ViewPlace};
use crate::drawing::weld::WeldAnnotation;
use crate::drawing::{Drawing, Source};
use crate::drawing_view::{ViewDirection, ViewOverrides};
use crate::ids::{self, IdSource};

thread_local! {
    /// How many paths [`Moved::path`] looked at.
    pub(super) static LOOKED_AT: Cell<usize> = const { Cell::new(0) };
}

fn drawing() -> (Drawing, u64) {
    let mut ids = IdSource::seeded(41888);
    let sheet = Sheet::standard(PaperSize::A3, Orientation::Landscape);
    let mut d = Drawing::new("Part", "en", "Sheet 1", sheet, None, &BTreeSet::new(), &mut ids).unwrap();
    let source = d.allocate_id(&mut ids).unwrap();
    d.sources.push(Source { id: source, path: None });
    let view = d.allocate_id(&mut ids).unwrap();
    d.add_views([Arc::new(View {
        id: view,
        sheet: d.sheets[0].id,
        kind: ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) },
        place: ViewPlace::At([100.0, 100.0]),
        settings: ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() },
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    (d, view)
}

fn edge(name: &str) -> ModelEdge {
    ModelEdge { body: "Part".into(), origin_feature: 1, name: name.into(), path: vec![2] }
}

fn face(name: &str) -> ModelFace {
    ModelFace { body: "Part".into(), origin_feature: 1, name: name.into(), path: vec![2] }
}

fn point(name: &str) -> ModelPoint {
    serde_json::from_value(json!({"body": "Part", "origin_feature": 1, "edges": [name], "path": [2]})).unwrap()
}

/// Every kind of dimension that names a body by a path, each reference through the placement 2.
fn dimension_kinds() -> Vec<Value> {
    let edge = json!({"body": "Part", "origin_feature": 1, "name": "e", "path": [2]});
    let corner = json!({"body": "Part", "origin_feature": 1, "edges": ["e"], "path": [2]});
    let sharp = json!({"intersection": {"a": {"edge": edge}, "b": {"axis": edge}}});
    let crossing = json!({"crossing": {"edge": edge, "near": [0.0, 0.0, 0.0]}});
    let id = ids::encode(7);
    vec![
        json!({"linear": {"a": corner, "b": sharp, "direction": "aligned", "reading": "true"}}),
        json!({"length": {"edge": edge, "direction": "aligned", "reading": "true"}}),
        json!({"angle": {"a": edge, "b": {"axis": edge}, "reading": "true"}}),
        json!({"radial": {"edge": edge}}),
        json!({"chain": {"points": [corner, sharp, crossing], "direction": "aligned"}}),
        json!({"baseline": {"origin": corner, "targets": [corner, crossing], "direction": "aligned"}}),
        json!({"ordinate": {"origin": corner, "targets": [corner, crossing], "direction": "aligned"}}),
        json!({"cylinder": {"face": edge}}),
        json!({"sphere": {"face": edge}}),
        json!({"cone": {"face": edge}}),
        json!({"torus": {"face": edge}}),
        json!({"silhouettes": {"a": {"face": edge, "side": "near"}, "b": {"face": edge, "side": "far"}, "direction": "vertical"}}),
        json!({"faces": {"a": edge, "b": edge, "direction": "aligned"}}),
        json!({"centres": {"a": {"point": corner}, "b": {"edge": edge}, "direction": "aligned", "reading": "projected"}}),
        json!({"centre_angle": {"a": {"edge": edge}, "b": {"radius": {"circle": id, "hole": edge}}, "reading": "projected"}}),
    ]
}

/// The `body` and `path` of every reference to a body in `v`, wherever it is.
fn references(v: &Value, out: &mut Vec<Value>) {
    match v {
        Value::Array(items) => items.iter().for_each(|v| references(v, out)),
        Value::Object(fields) => {
            if let Some(body) = fields.get("body") {
                out.push(json!([body, fields.get("path")]));
            }
            fields.values().for_each(|v| references(v, out));
        }
        _ => {}
    }
}

/// [`Drawing::each_reference_mut`] reaches every reference of every kind of record, for a rename of its body
/// and a move of its part alike: what it leaves out is found in the drawing as it is saved. A new field
/// of a drawing doesn't build until `each_reference_mut` names it, and a new kind of dimension until it reads it.
#[test]
fn every_kind_of_reference_gives_its_body_and_its_path() {
    let (mut d, view) = drawing();
    let mut next = 100;
    let mut id = || {
        next += 1;
        next
    };
    for kind in dimension_kinds() {
        let record = json!({
            "id": ids::encode(id()), "view": ids::encode(view), "kind": kind, "offset_mm": 10.0, "text": {"at": [0.0, -20.0]}, "decimals": 2
        });
        let made: Dimension = serde_json::from_value(record).unwrap_or_else(|e| panic!("{kind}: {e}"));
        d.dimensions.push(Arc::new(made));
    }
    let on_edge = || Controls::Edge { edge: edge("e"), along: None };
    let anchors = || [Anchor::Edge { view, edge: edge("e"), along: None, nearest: false }, Anchor::Corner { view, point: point("e") }];
    let at = [0.0, 0.0];
    Arc::make_mut(&mut d.views[0]).centre_marks = Some(AutoMarks { exclude: vec![edge("e")], kinds: None });
    d.balloons.add([Arc::new(Balloon { id: id(), view, edge: edge("e"), at, parts_list: None, along: None, tip: None })]);
    let mark = CentreMark { id: id(), view, edge: edge("e"), overshoot_mm: 2.0, end_overshoot_mm: None, along: Some(edge("f")) };
    d.centre_marks.add([Arc::new(mark)]);
    for runs in [LineEnds::Points { a: point("e"), b: point("f") }, LineEnds::Between { a: edge("e"), b: edge("f") }] {
        d.centre_lines.add([Arc::new(CentreLine { id: id(), view, runs, overshoot_mm: 2.0, end_overshoot_mm: None })]);
    }
    d.centre_circles.add([Arc::new(CentreCircle { id: id(), view, holes: vec![edge("e"), edge("f")], overshoot_mm: 2.0, from_centre: false })]);
    for anchor in anchors() {
        d.notes.add([Arc::new(Note {
            id: id(),
            anchor: anchor.clone(),
            at,
            content: Content(vec![Part::Text("note".into())]),
            cap_mm: None,
            wrap_mm: None,
            align: None,
            rotation: 0.0,
            branches: vec![Branch::Edge(edge("e")), Branch::Corner(point("e"))],
            hardware: None,
            joint: None,
            format: false,
        })]);
        d.placed_symbols.add([Arc::new(PlacedSymbol { id: id(), symbol: 9, anchor, at, scale: 1.0, angle: 0.0, answers: BTreeMap::new() })]);
    }
    let axes = [Controls::Axis(AxisPick::Edge { edge: edge("e"), along: None }), Controls::Axis(AxisPick::Face { face: face("f"), end: at })];
    for controls in [on_edge(), Controls::Face { face: face("f"), end: at }].into_iter().chain(axes) {
        d.feature_frames.add([Arc::new(FeatureFrame {
            id: id(),
            view,
            controls: controls.clone(),
            at,
            characteristic: Characteristic::Position,
            zone: Zone { value_mm: 0.1, shape: ZoneShape::Width, material: None, projected_height_mm: None },
            tolerance_text: String::new(),
            datums: Vec::new(),
        })]);
        d.datum_features.add([Arc::new(DatumFeature { id: id(), view, controls: controls.clone(), at, letters: "A".into() })]);
        let weld = Weld { arrow_side: None, other_side: None, all_round: false, field: false, tail: None };
        d.weld_annotations.add([Arc::new(WeldAnnotation { id: id(), view, controls, at, weld, system_b: false })]);
    }

    let mut reached = 0;
    d.each_reference_mut(&mut |r| {
        reached += 1;
        assert_eq!((r.body.as_str(), r.path.as_ref().map(|p| p.as_slice())), ("Part", Some(&[2][..])));
        *r.body = "Renamed".into();
        if let Some(path) = r.path {
            *path = vec![9, 2];
        }
    });
    let saved = serde_json::to_value(&d).unwrap();
    let mut found = Vec::new();
    references(&saved, &mut found);
    assert!(found.iter().all(|found| *found == json!(["Renamed", [9, 2]])), "{saved}");
    assert_eq!(found.len(), reached);
}

/// A design with a part, `Part`, in the root and an empty component beside it, and a drawing with a
/// balloon on the part: the design, the part's placement and the other component with its placement.
fn design() -> (Document, u64, [u64; 2]) {
    let mut doc = Document::default();
    let part = doc.add_component(Some("Part"), 0).unwrap();
    let asm = doc.add_component(Some("Asm"), 0).unwrap();
    let (placed, beside) = (doc.occurrence_of(part).unwrap().id, doc.occurrence_of(asm).unwrap().id);
    let (mut d, view) = drawing();
    let edge = ModelEdge { path: vec![placed], ..edge("e") };
    d.balloons.add([Arc::new(Balloon { id: 100, view, edge, at: [0.0, 0.0], parts_list: None, along: None, tip: None })]);
    Arc::make_mut(&mut d.views[0]).settings.hide = Some(vec![vec![placed]].into());
    d.validate().unwrap();
    doc.put_drawing(Arc::new(d));
    (doc, placed, [asm, beside])
}

/// The drawings are gone through after every command, so a command that moves no part looks at no
/// reference: another name for the design, a new or a removed placement, a placement moved in its parent.
#[test]
fn a_command_that_moves_no_part_looks_at_no_reference() {
    let (doc, placed, [asm, beside]) = design();
    let looked = |after: &Document| {
        LOOKED_AT.with(|n| n.set(0));
        let followed = after.drawings_following_moves(&doc);
        (followed.len(), LOOKED_AT.with(Cell::get))
    };
    let changed = |change: &dyn Fn(&mut Document)| {
        let mut after = doc.clone();
        change(&mut after);
        after
    };
    assert_eq!(looked(&changed(&|doc| doc.name = "Other".into())), (0, 0));
    assert_eq!(looked(&changed(&|doc| assert!(doc.add_occurrence(asm, 0, IDENTITY).is_ok()))), (0, 0));
    assert_eq!(looked(&changed(&|doc| assert!(doc.remove_occurrences(&BTreeSet::from([beside])).is_empty()))), (0, 0));
    let shifted = changed(&|doc| doc.occurrences.iter_mut().filter(|o| o.id == placed).for_each(|o| o.transform[3][0] = 5.0));
    assert_eq!(looked(&shifted), (0, 0));

    // The part put in the other component: the balloon's path and the hidden one are looked at once each.
    let nested = changed(&|doc| doc.occurrences.iter_mut().filter(|o| o.id == placed).for_each(|o| o.parent = asm));
    assert_eq!(looked(&nested), (1, 2));
    let followed = &nested.drawings_following_moves(&doc)[0];
    assert_eq!(followed.balloons[0].edge.path, [beside, placed]);
    assert_eq!(followed.views[0].settings.hide.as_deref().unwrap(), [vec![beside, placed]]);
    // Without a drawing nothing is.
    let (mut before, mut after) = (doc.clone(), nested.clone());
    (before.drawings, after.drawings) = Default::default();
    assert!(after.drawings_following_moves(&before).is_empty());
}

/// A part put in a component that is placed many times follows to the one placement that is where it was,
/// as long as every placement was looked at: with more than [`MAX_FOUND`] it stays as it is (#42270's
/// review), as another one in the same place could be among the rest.
#[test]
fn a_reference_stays_when_there_are_more_placements_than_are_looked_at() {
    for (placements, follows) in [(MAX_FOUND, true), (MAX_FOUND + 1, false)] {
        let (mut doc, placed, [asm, beside]) = design();
        for i in 1..placements {
            let mut away = IDENTITY;
            away[3][0] = 10.0 * i as f64;
            doc.add_occurrence(asm, 0, away).unwrap();
        }
        assert_eq!(doc.occurrences.iter().filter(|o| o.component == asm).count(), placements);
        let mut nested = doc.clone();
        nested.occurrences.iter_mut().filter(|o| o.id == placed).for_each(|o| o.parent = asm);
        let followed = nested.drawings_following_moves(&doc);
        let paths: Vec<_> = followed.iter().map(|d| d.balloons[0].edge.path.clone()).collect();
        let expected = if follows { vec![vec![beside, placed]] } else { Vec::new() };
        assert_eq!(paths, expected, "{placements} placements");
    }
}
