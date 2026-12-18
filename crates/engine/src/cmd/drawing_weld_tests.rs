use super::*;
use solidcraft_derive::json;
use solidcraft_doc::drawing::view::{View, ViewKind, ViewPlace};
use solidcraft_doc::drawing_view::{ViewDirection, ViewOverrides};
use solidcraft_geom::{drawing_view::NamedView, paper::ObjectKind, prelude::*};
use solidcraft_kernel::api::record::Vec3;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn refused(s: &mut Session, command: &str, params: Value) -> String {
    match s.execute(command, &params) {
        Ok(reply) => panic!("{command} should refuse: {reply}"),
        Err(e) => e.to_string(),
    }
}

/// An 80 × 40 × 30 box with a 6 mm hole along Y, on a front view at 1:1: its top front edge, and
/// the hole's circle.
fn fixture() -> (Session, String, usize, usize) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": "Hole"}),
    );
    let state = s.model.state();
    let mesh = state.body("Box").unwrap().mesh();
    // The hole's front rim, picked exactly at the known point on it (centre + radius along X).
    let hole = solidcraft_kernel::pick_edges(&state.body("Box").unwrap().body, &[solidcraft_kernel::EdgePick::Point(Vec3::new(46.0, 0.0, 15.0))])
        .unwrap()[0];
    let top = mesh.edges.iter().position(|line| line.iter().all(|p| p.y.abs() < 1e-9 && (p.z - 30.0).abs() < 1e-9) && line.len() >= 2).unwrap();
    run(&mut s, "drawing.create", json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let id = d.allocate_id(&mut ids::IdSource::seeded(33763)).unwrap();
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    d.add_views([Arc::new(View {
        id,
        sheet,
        kind: ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) },
        place: ViewPlace::At([200.0, 150.0]),
        settings: ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() },
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    (s, ids::encode(id), top, hole)
}

fn edge(index: usize) -> Value {
    json!({"edge": {"body": "Box", "index": index}})
}

fn fillet(leg_mm: f64) -> Value {
    json!({
        "arrow_side": {
            "kind": "fillet",
            "size": {"kind": "leg", "mm": leg_mm},
            "length_mm": null,
            "intermittent": null,
            "contour": null
        },
        "other_side": null,
        "all_round": false,
        "field": false,
        "tail": null
    })
}

#[test]
fn add_edit_inspect_remove_dry_run_and_undo() {
    let (mut s, view, top, _) = fixture();
    let before = s.drawing("test").unwrap().to_json().unwrap();

    // dry_run leaves document byte-identical.
    let dry = run(&mut s, WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0), "dry_run": true}));
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["status"], "ok");
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);

    // Add with default convention -> iso2553_2019_a below.
    let added = run(&mut s, WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}));
    let id = added["weld"].as_str().unwrap().to_owned();
    assert_eq!(added["status"], "ok");
    assert_eq!(added["record"]["convention"], json!({"iso2553_2019_a": {"identification": "below"}}));
    assert!(added["text"].as_str().unwrap().contains("fillet"));

    // Inspect returns the same record and status.
    let inspected = run(&mut s, WELD_INSPECT, json!({"weld": id}));
    assert_eq!(inspected["record"], added["record"]);
    assert_eq!(inspected["status"], "ok");

    // Edit dry_run leaves record unchanged.
    let after_add = s.drawing("test").unwrap().to_json().unwrap();
    let dry_edit = run(&mut s, WELD_EDIT, json!({"weld": id, "set": {"convention": "iso2553_2019_b"}, "dry_run": true}));
    assert_eq!(dry_edit["dry_run"], true);
    assert_eq!(dry_edit["changed"], json!(["convention"]));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), after_add);

    // Edit for real: convention + at + weld.
    let edited = run(&mut s, WELD_EDIT, json!({"weld": id, "set": {"convention": "aws_a2_4_2020", "at": [15, 30], "weld": fillet(6.0)}}));
    assert_eq!(edited["changed"], json!(["at", "weld", "convention"]));
    let inspected2 = run(&mut s, WELD_INSPECT, json!({"weld": id}));
    assert_eq!(inspected2["record"]["convention"], "aws_a2_4_2020");
    assert_eq!(inspected2["record"]["at"], json!([15.0, 30.0]));

    // Remove and undo all three steps back to before.
    let removed = run(&mut s, WELD_REMOVE, json!({"weld": id}));
    assert_eq!(removed["changed"], json!(["removed"]));
    assert!(s.drawing("test").unwrap().weld_annotations.is_empty());

    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

#[test]
fn conventions_deserialize_all_three_wire_forms() {
    let (mut s, view, top, _) = fixture();
    for (i, conv) in [
        json!("iso2553_2019_b"),
        json!("aws_a2_4_2020"),
        json!({"iso2553_2019_a": {"identification": "above"}}),
        json!({"iso2553_2019_a": {"identification": "below"}}),
    ]
    .into_iter()
    .enumerate()
    {
        let reply = run(
            &mut s,
            WELD_ADD,
            json!({"view": view, "controls": edge(top), "at": [10.0 + i as f64 * 5.0, 25.0], "weld": fillet(5.0), "convention": conv}),
        );
        assert_eq!(reply["record"]["convention"], conv);
    }
}

#[test]
fn hostile_params_and_aws_unsupported_size_are_refused_without_saving() {
    let (mut s, view, top, hole) = fixture();
    let dim = run(
        &mut s,
        "drawing.dimension.add",
        json!({"view": view, "kind": {"radial": {"edge": {"body": "Box", "index": hole}}}, "text_to_mm": [30, 30]}),
    )["dimension"]
        .clone();
    let before = s.drawing("test").unwrap().to_json().unwrap();

    // Bad id, non-finite at, dimension control, unknown field, AWS-unsupported deep penetration throat.
    refused(&mut s, WELD_ADD, json!({"view": "not_an_id", "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}));
    refused(&mut s, WELD_ADD, json!({"view": view, "controls": edge(top), "at": [f64::NAN, 25.0], "weld": fillet(5.0)}));
    refused(&mut s, WELD_ADD, json!({"view": view, "controls": {"dimension": dim}, "at": [10, 25], "weld": fillet(5.0)}));
    refused(&mut s, WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0), "extra": 1}));
    let deep = json!({
        "arrow_side": {
            "kind": "fillet",
            "size": {"kind": "deep_penetration_throat", "mm": {"total_mm": 6.0, "nominal_mm": 4.0}},
            "length_mm": null,
            "intermittent": null,
            "contour": null
        },
        "other_side": null,
        "all_round": false,
        "field": false,
        "tail": null
    });
    refused(&mut s, WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": deep, "convention": "aws_a2_4_2020"}));

    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

#[test]
fn lost_reference_keeps_symbol_allows_non_control_edits_and_reports_in_check() {
    let (mut s, view, _, hole) = fixture();
    let added = run(&mut s, WELD_ADD, json!({"view": view, "controls": edge(hole), "at": [10, 25], "weld": fillet(5.0)}));
    let id = added["weld"].as_str().unwrap().to_owned();

    // Suppress the hole so its edge reference is lost.
    run(&mut s, "timeline.suppress", json!({"feature": "Hole", "suppressed": true}));

    let inspected = run(&mut s, WELD_INSPECT, json!({"weld": id}));
    assert_eq!(inspected["status"], "suppressed");
    assert!(!inspected["attention"].as_array().unwrap().is_empty());

    // Editing weld/convention/at on a broken reference must still succeed.
    run(&mut s, WELD_EDIT, json!({"weld": id, "set": {"at": [20, 30], "weld": fillet(8.0)}}));
    // Editing controls on a broken reference must refuse.
    refused(&mut s, WELD_EDIT, json!({"weld": id, "set": {"controls": edge(hole)}}));

    let check = run(&mut s, "drawing.check", json!({}));
    let findings = check["findings"].as_array().unwrap();
    assert!(
        findings.iter().any(|f| f["object"]["kind"] == "weld_annotation" && f["object"]["id"] == id),
        "expected weld_annotation finding in {findings:?}"
    );
}

#[test]
fn units_rounding_to_zero_reports_failed_in_check_and_set_invalidates_scene_cache() {
    let (mut s, view, top, _) = fixture();
    let added = run(&mut s, WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}));
    let id = added["weld"].as_str().unwrap().to_owned();
    let raw_id = ids::decode(&id).unwrap();

    let stroke_span_y = |items: &[solidcraft_geom::paper::Item]| -> f64 {
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for item in items {
            if let solidcraft_geom::paper::Item::Stroke { path, .. } = item {
                for p in path.iter().flat_map(|piece| [piece.start(), piece.end()]) {
                    min_y = min_y.min(p.y);
                    max_y = max_y.max(p.y);
                }
            }
        }
        max_y - min_y
    };

    // Scene extract has WeldAnnotation group with non-empty items and positive bounds, and
    // drawing.set invalidates the scene cache.
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let settled = |s: &mut Session| {
        let mut answer = crate::drawing_scene::extract(s, sheet).unwrap();
        while crate::drawing_scene::step(s) || answer.waiting_for_fonts {
            answer = crate::drawing_scene::extract(s, sheet).unwrap();
        }
        crate::drawing_scene::extract(s, sheet).unwrap()
    };
    let first = settled(&mut s);
    let g1 = first.scene.groups.iter().find(|g| g.object == raw_id && g.kind == ObjectKind::WeldAnnotation).unwrap();
    assert!(!g1.items.is_empty());
    let span1 = stroke_span_y(&g1.items);
    assert!(span1 > 0.0);

    // Changing text_height or units via drawing.set invalidates the cache and redraws the weld group.
    run(&mut s, "drawing.set", json!({"text_height": 7.0}));
    let second = settled(&mut s);
    assert_ne!(second.generation, first.generation);
    assert_ne!(second.scene, first.scene);
    let g2 = second.scene.groups.iter().find(|g| g.object == raw_id && g.kind == ObjectKind::WeldAnnotation).unwrap();
    assert!(stroke_span_y(&g2.items) > span1, "larger text_height should grow weld symbol bounds");

    run(&mut s, "drawing.set", json!({"units": "in"}));
    let third = settled(&mut s);
    assert_ne!(third.generation, second.generation);
    assert_ne!(third.scene, second.scene);

    // Edit weld to 0.05 mm (valid in mm at 2 decimals, but rounds to 0.00 in inches: 0.05 / 25.4 ≈ 0.002 in).
    run(&mut s, "drawing.set", json!({"units": "mm"}));
    run(&mut s, WELD_EDIT, json!({"weld": id, "set": {"weld": fillet(0.05)}}));
    run(&mut s, "drawing.set", json!({"units": "in"}));

    let check = run(&mut s, "drawing.check", json!({}));
    let findings = check["findings"].as_array().unwrap();
    assert!(
        findings.iter().any(|f| f["object"]["kind"] == "weld_annotation" && f["object"]["id"] == id && f["kind"] == "failed"),
        "expected failed finding when weld size rounds to zero in inches: {findings:?}"
    );
}

#[test]
fn default_convention_follows_standard_and_units() {
    let (mut s, view, top, _) = fixture();

    // Default ISO / mm drawing picks ISO 2553-2019 system A (below).
    let iso = run(&mut s, WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}));
    assert_eq!(iso["record"]["convention"], json!({"iso2553_2019_a": {"identification": "below"}}));

    // Inch units pick AWS A2.4-2020.
    run(&mut s, "drawing.set", json!({"units": "in"}));
    let inch = run(&mut s, WELD_ADD, json!({"view": view, "controls": edge(top), "at": [20, 25], "weld": fillet(5.0)}));
    assert_eq!(inch["record"]["convention"], json!("aws_a2_4_2020"));

    // Back to mm, but ASME standard picks AWS A2.4-2020.
    run(&mut s, "drawing.set", json!({"units": "mm"}));
    run(&mut s, "drawing.gdt.standard", json!({"standard": "asme"}));
    let asme = run(&mut s, WELD_ADD, json!({"view": view, "controls": edge(top), "at": [30, 25], "weld": fillet(5.0)}));
    assert_eq!(asme["record"]["convention"], json!("aws_a2_4_2020"));
}

#[test]
fn move_delete_cascade_and_svg_dxf_export() {
    let (mut s, view, top, _) = fixture();
    let sheet_id = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let svg_before = run(&mut s, "drawing.export", json!({"sheet": sheet_id}))["svg"].as_str().unwrap().to_owned();
    let dxf_before = run(&mut s, "drawing.export", json!({"sheet": sheet_id, "format": "dxf"}))["dxf"].as_str().unwrap().to_owned();

    let added = run(&mut s, WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}));
    let id = added["weld"].as_str().unwrap().to_owned();
    let raw_id = ids::decode(&id).unwrap();
    let drawing_id = ids::encode(s.drawing("test").unwrap().id);

    // Move shifts `at`.
    run(&mut s, "drawing.object.move", json!({"objects": [id], "by_mm": [12.0, -5.0]}));
    let moved = s.drawing("test").unwrap().weld_annotation(raw_id).unwrap().at;
    assert!((moved[0] - 22.0).abs() < 1e-9 && (moved[1] - 20.0).abs() < 1e-9);

    // SVG and DXF export contain the weld annotation.
    let svg_reply = run(&mut s, "drawing.export", json!({"sheet": sheet_id}));
    let dxf_reply = run(&mut s, "drawing.export", json!({"sheet": sheet_id, "format": "dxf"}));
    let svg = svg_reply["svg"].as_str().unwrap();
    let dxf = dxf_reply["dxf"].as_str().unwrap();
    assert!(svg.len() > svg_before.len(), "svg should include the added weld symbol geometry");
    assert!(dxf.len() > dxf_before.len(), "dxf should include the added weld symbol entities");

    // Deleting the view cascades to its weld annotations.
    let del_view = run(&mut s, "selection.delete", json!({"items": [{"type": "drawing", "drawing": drawing_id, "object": view}]}));
    assert_eq!(del_view["weld_annotations"], json!([id]));
    assert!(s.drawing("test").unwrap().weld_annotations.is_empty());

    // Undo and delete the weld annotation directly.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().weld_annotations.len(), 1);
    let del_weld = run(&mut s, "selection.delete", json!({"items": [{"type": "drawing", "drawing": drawing_id, "object": id}]}));
    assert_eq!(del_weld["weld_annotations"], json!([id]));
    assert!(s.drawing("test").unwrap().weld_annotations.is_empty());
}

#[test]
fn face_controls_take_the_nested_wire_form() {
    let (mut s, view, _, _) = fixture();
    // The flat {"face": pick, "end": ...} form the old docs showed is not the wire form.
    refused(&mut s, WELD_ADD, json!({"view": view, "controls": {"face": [46, 20, 15], "end": [6, 0]}, "at": [10, 25], "weld": fillet(5.0)}));
    let added = run(
        &mut s,
        WELD_ADD,
        json!({"view": view, "controls": {"face": {"face": [46, 20, 15], "end": [6, 0]}}, "at": [10, 25], "weld": fillet(5.0)}),
    );
    assert_eq!(added["status"], "ok");
    assert_eq!(added["record"]["controls"]["face"]["end"], json!([6.0, 0.0]));
}

#[test]
fn rotating_the_view_turns_weld_offsets_with_it() {
    let (mut s, view, _, _) = fixture();
    let added = run(
        &mut s,
        WELD_ADD,
        json!({"view": view, "controls": {"face": {"face": [46, 20, 15], "end": [6, 0]}}, "at": [10, 20], "weld": fillet(5.0)}),
    );
    let raw_id = ids::decode(added["weld"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"rotation": 90}}));
    let weld = s.drawing("test").unwrap().weld_annotation(raw_id).unwrap();
    assert!((weld.at[0] + 20.0).abs() < 1e-9 && (weld.at[1] - 10.0).abs() < 1e-9, "at turned: {:?}", weld.at);
    let Controls::Face { end, .. } = &weld.controls else { panic!("a face weld: {:?}", weld.controls) };
    assert!(end[0].abs() < 1e-9 && (end[1] - 6.0).abs() < 1e-9, "the leader end turned: {end:?}");
}

#[test]
fn welds_on_a_view_of_another_design_are_not_drawn_or_exported() {
    let (mut s, view, top, _) = fixture();
    let added = run(&mut s, WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}));
    let raw_id = ids::decode(added["weld"].as_str().unwrap()).unwrap();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let settled = |s: &mut Session| {
        let mut answer = crate::drawing_scene::extract(s, sheet).unwrap();
        while crate::drawing_scene::step(s) || answer.waiting_for_fonts {
            answer = crate::drawing_scene::extract(s, sheet).unwrap();
        }
        crate::drawing_scene::extract(s, sheet).unwrap()
    };
    assert!(settled(&mut s).scene.groups.iter().any(|g| g.object == raw_id));

    // The view now names another design's file: neither the sheet built from it nor the cached
    // scene may draw the weld from the host's geometry.
    let folder = crate::tests::Folder::new("weld-another-design");
    let path = folder.path("foreign.sc");
    let mut foreign = Session::default();
    run(&mut foreign, "solid.box", json!({"length": 24, "width": 12, "height": 8, "body_name": "Foreign"}));
    run(&mut foreign, "file.save", json!({"path": path}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": path}));
    assert!(reopened.model.state().body("Foreign").is_some());
    let mut drawing = (**s.drawing("test").unwrap()).clone();
    drawing.sources[0].path = Some(path);
    drawing.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(drawing));
    let drawing = s.drawing("test").unwrap().clone();
    let once = crate::drawing_scene::build(&s, &drawing, sheet).unwrap();
    let shown = settled(&mut s);
    for scene in [&once.scene, shown.scene.as_ref()] {
        assert!(!scene.groups.iter().any(|g| g.object == raw_id), "a foreign view's weld must not be drawn");
    }
    for failures in [&once.annotation_failures, &shown.annotation_failures] {
        assert!(failures.iter().any(|f| f.object == raw_id && f.reason.contains("another design")), "{failures:?}");
    }
}
