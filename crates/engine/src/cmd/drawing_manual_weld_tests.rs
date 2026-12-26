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
    let dry = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0), "dry_run": true}));
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["status"], "ok");
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);

    // Add on the default ISO profile: drawn as ISO 2553 system A, and no convention is saved.
    let added = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}));
    let id = added["weld"].as_str().unwrap().to_owned();
    assert_eq!(added["status"], "ok");
    assert_eq!(added["drawn_to"], "iso2553_2019_a");
    assert!(added["record"].get("convention").is_none(), "no convention saved: {}", added["record"]);
    assert!(added["record"].get("system_b").is_none(), "system_b false is not saved: {}", added["record"]);
    assert!(added["text"].as_str().unwrap().contains("fillet"));

    // Inspect returns the same record, drawn convention and status.
    let inspected = run(&mut s, MANUAL_WELD_INSPECT, json!({"weld": id}));
    assert_eq!(inspected["record"], added["record"]);
    assert_eq!(inspected["drawn_to"], "iso2553_2019_a");
    assert_eq!(inspected["status"], "ok");

    // Edit dry_run leaves record unchanged.
    let after_add = s.drawing("test").unwrap().to_json().unwrap();
    let dry_edit = run(&mut s, MANUAL_WELD_EDIT, json!({"weld": id, "set": {"system_b": true}, "dry_run": true}));
    assert_eq!(dry_edit["dry_run"], true);
    assert_eq!(dry_edit["changed"], json!(["system_b"]));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), after_add);

    // Edit for real: system_b + at + weld.
    let edited = run(&mut s, MANUAL_WELD_EDIT, json!({"weld": id, "set": {"system_b": true, "at": [15, 30], "weld": fillet(6.0)}}));
    assert_eq!(edited["changed"], json!(["at", "weld", "system_b"]));
    let inspected2 = run(&mut s, MANUAL_WELD_INSPECT, json!({"weld": id}));
    assert_eq!(inspected2["record"]["system_b"], true);
    assert_eq!(inspected2["drawn_to"], "iso2553_2019_b");
    assert_eq!(inspected2["record"]["at"], json!([15.0, 30.0]));

    // Remove and undo all three steps back to before.
    let removed = run(&mut s, MANUAL_WELD_REMOVE, json!({"weld": id}));
    assert_eq!(removed["changed"], json!(["removed"]));
    assert!(s.drawing("test").unwrap().weld_annotations.is_empty());

    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

#[test]
fn system_b_is_saved_and_the_old_convention_wire_forms_are_refused() {
    let (mut s, view, top, _) = fixture();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    // The convention is no longer a parameter: the drawing's profile decides it.
    refused(
        &mut s,
        MANUAL_WELD_ADD,
        json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0), "convention": "iso2553_2019_b"}),
    );
    refused(
        &mut s,
        MANUAL_WELD_ADD,
        json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0), "convention": {"iso2553_2019_a": {"identification": "above"}}}),
    );
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);

    let b = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0), "system_b": true}));
    assert_eq!(b["record"]["system_b"], true);
    assert_eq!(b["drawn_to"], "iso2553_2019_b");
    let a = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [20, 25], "weld": fillet(5.0), "system_b": false}));
    assert!(a["record"].get("system_b").is_none(), "{}", a["record"]);
    assert_eq!(a["drawn_to"], "iso2553_2019_a");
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
    refused(&mut s, MANUAL_WELD_ADD, json!({"view": "not_an_id", "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}));
    refused(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [f64::NAN, 25.0], "weld": fillet(5.0)}));
    refused(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": {"dimension": dim}, "at": [10, 25], "weld": fillet(5.0)}));
    refused(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0), "extra": 1}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);

    // Under the ASME profile (AWS A2.4), a deep penetration throat has no form and is refused.
    run(&mut s, "drawing.set", json!({"profile": "asme_y14_5"}));
    let asme_before = s.drawing("test").unwrap().to_json().unwrap();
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
    refused(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": deep}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), asme_before);
}

#[test]
fn lost_reference_keeps_symbol_allows_non_control_edits_and_reports_in_check() {
    let (mut s, view, _, hole) = fixture();
    let added = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(hole), "at": [10, 25], "weld": fillet(5.0)}));
    let id = added["weld"].as_str().unwrap().to_owned();

    // Suppress the hole so its edge reference is lost.
    run(&mut s, "timeline.suppress", json!({"feature": "Hole", "suppressed": true}));

    let inspected = run(&mut s, MANUAL_WELD_INSPECT, json!({"weld": id}));
    assert_eq!(inspected["status"], "suppressed");
    assert!(!inspected["attention"].as_array().unwrap().is_empty());

    // Editing weld/system_b/at on a broken reference must still succeed.
    run(&mut s, MANUAL_WELD_EDIT, json!({"weld": id, "set": {"at": [20, 30], "weld": fillet(8.0)}}));
    // Editing controls on a broken reference must refuse.
    refused(&mut s, MANUAL_WELD_EDIT, json!({"weld": id, "set": {"controls": edge(hole)}}));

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
    let added = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}));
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
    run(&mut s, MANUAL_WELD_EDIT, json!({"weld": id, "set": {"weld": fillet(0.05)}}));
    run(&mut s, "drawing.set", json!({"units": "in"}));

    let check = run(&mut s, "drawing.check", json!({}));
    let findings = check["findings"].as_array().unwrap();
    assert!(
        findings.iter().any(|f| f["object"]["kind"] == "weld_annotation" && f["object"]["id"] == id && f["kind"] == "failed"),
        "expected failed finding when weld size rounds to zero in inches: {findings:?}"
    );
}

#[test]
fn drawn_convention_follows_the_drafting_profile_not_units_or_gdt_standard() {
    let (mut s, view, top, _) = fixture();

    // Default ISO drawing: ISO 2553-2019 system A (identification line below); nothing saved.
    let iso = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}));
    let iso_id = iso["weld"].as_str().unwrap().to_owned();
    assert_eq!(iso["drawn_to"], "iso2553_2019_a");
    assert!(iso["record"].get("convention").is_none(), "{}", iso["record"]);

    // A saved ISO profile decides it, even when the units are inches or the GD&T standard is ASME
    // (which can differ from the profile): RFC 0025 4.6.
    run(&mut s, "drawing.set", json!({"profile": "iso_decimal_point"}));
    run(&mut s, "drawing.set", json!({"units": "in"}));
    let inch = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [20, 25], "weld": fillet(5.0)}));
    assert_eq!(inch["drawn_to"], "iso2553_2019_a");
    run(&mut s, "drawing.set", json!({"units": "mm"}));
    run(&mut s, "drawing.gdt.standard", json!({"standard": "asme"}));
    let gdt = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [30, 25], "weld": fillet(5.0)}));
    assert_eq!(gdt["drawn_to"], "iso2553_2019_a");

    // The ASME drafting profile draws AWS A2.4, including symbols added before the switch.
    run(&mut s, "drawing.set", json!({"profile": "asme_y14_5"}));
    assert_eq!(run(&mut s, MANUAL_WELD_INSPECT, json!({"weld": iso_id}))["drawn_to"], "aws_a2_4_2020");

    // System B is stored on an ASME drawing (where AWS draws instead) and honoured once the profile is ISO again.
    let b = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [40, 25], "weld": fillet(5.0), "system_b": true}));
    let b_id = b["weld"].as_str().unwrap().to_owned();
    assert_eq!(b["record"]["system_b"], true);
    assert_eq!(b["drawn_to"], "aws_a2_4_2020");
    assert!(b["attention"].to_string().contains("ISO 2553 system B"), "{}", b["attention"]);
    let edited = run(&mut s, MANUAL_WELD_EDIT, json!({"weld": iso_id, "set": {"system_b": true}, "dry_run": true}));
    assert!(edited["attention"].to_string().contains("ISO 2553 system B"), "{}", edited["attention"]);
    run(&mut s, "drawing.set", json!({"profile": "iso_decimal_point"}));
    assert_eq!(run(&mut s, MANUAL_WELD_INSPECT, json!({"weld": b_id}))["drawn_to"], "iso2553_2019_b");
    assert_eq!(run(&mut s, MANUAL_WELD_INSPECT, json!({"weld": iso_id}))["drawn_to"], "iso2553_2019_a");
}

#[test]
fn switching_the_drafting_profile_redraws_the_weld_symbol_and_invalidates_the_scene_cache() {
    let (mut s, view, top, _) = fixture();
    let added = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}));
    let raw_id = ids::decode(added["weld"].as_str().unwrap()).unwrap();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let settled = |s: &mut Session| {
        let mut answer = crate::drawing_scene::extract(s, sheet).unwrap();
        while crate::drawing_scene::step(s) || answer.waiting_for_fonts {
            answer = crate::drawing_scene::extract(s, sheet).unwrap();
        }
        crate::drawing_scene::extract(s, sheet).unwrap()
    };
    let iso = settled(&mut s);
    let group = |scene: &crate::drawing_scene::SheetView| {
        scene.scene.groups.iter().find(|g| g.object == raw_id && g.kind == ObjectKind::WeldAnnotation).unwrap().items.clone()
    };
    let iso_items = group(&iso);
    assert!(!iso_items.is_empty());

    // The profile decides the drawn convention, so changing it must redraw the symbol.
    run(&mut s, "drawing.set", json!({"profile": "asme_y14_5"}));
    let aws = settled(&mut s);
    assert_ne!(aws.generation, iso.generation, "a profile change invalidates the scene cache");
    assert_ne!(group(&aws), iso_items, "ISO 2553-A and AWS A2.4 draw the symbol differently");

    // In inches, ISO decimal point and ASME share the same Lettering number format, so both
    // directions must still invalidate the scene cache.
    run(&mut s, "drawing.set", json!({"units": "in", "profile": "iso_decimal_point"}));
    let iso_in = settled(&mut s);
    let iso_in_items = group(&iso_in);
    run(&mut s, "drawing.set", json!({"profile": "asme_y14_5"}));
    let aws_in = settled(&mut s);
    assert_ne!(aws_in.generation, iso_in.generation, "ISO -> ASME in inches invalidates the scene cache");
    assert_ne!(group(&aws_in), iso_in_items, "ISO -> ASME in inches redraws the weld symbol");
    run(&mut s, "drawing.set", json!({"profile": "iso_decimal_point"}));
    let iso_in_back = settled(&mut s);
    assert_ne!(iso_in_back.generation, aws_in.generation, "ASME -> ISO in inches invalidates the scene cache");
    assert_eq!(group(&iso_in_back), iso_in_items, "ASME -> ISO in inches restores the ISO weld symbol");

    // In mm, a custom profile differing only in length_decimals must invalidate the scene cache.
    run(&mut s, "drawing.set", json!({"units": "mm", "profile": "iso_decimal_point"}));
    let iso_mm = settled(&mut s);
    let iso_mm_items = group(&iso_mm);
    let mut three_decimals = run(&mut s, "drawing.inspect", json!({}))["profile"].clone();
    three_decimals["length_decimals"] = json!(3);
    run(&mut s, "drawing.set", json!({"profile": three_decimals}));
    let three_mm = settled(&mut s);
    assert_ne!(three_mm.generation, iso_mm.generation, "length_decimals change invalidates the scene cache");
    assert_ne!(group(&three_mm), iso_mm_items, "length_decimals change redraws the weld symbol");
}

/// What the first sheet draws of weld annotation `weld` once its fonts and lines are ready.
fn symbol_items(s: &mut Session, weld: &str) -> Vec<solidcraft_geom::paper::Item> {
    let (sheet, weld) = (s.drawing("test").unwrap().sheets[0].id, ids::decode(weld).unwrap());
    let mut answer = crate::drawing_scene::extract(s, sheet).unwrap();
    while crate::drawing_scene::step(s) || answer.waiting_for_fonts {
        answer = crate::drawing_scene::extract(s, sheet).unwrap();
    }
    let answer = crate::drawing_scene::extract(s, sheet).unwrap();
    answer.scene.groups.iter().find(|g| g.object == weld && g.kind == ObjectKind::WeldAnnotation).unwrap().items.clone()
}

/// The open drawing's profile as `drawing.inspect` gives it, under the id `shop`.
fn shop_copy(s: &mut Session) -> Value {
    let mut copy = run(s, "drawing.inspect", json!({}))["profile"].clone();
    (copy["id"], copy["name"]) = (json!("shop"), json!("Shop"));
    copy
}

/// #40775: a company's copy of the ASME profile draws the AWS symbols the built-in draws, its
/// `weld_symbols` alone switches them, and one undo brings each change back.
#[test]
fn a_copy_of_the_asme_profile_keeps_its_aws_symbols_under_any_id() {
    let (mut s, view, top, _) = fixture();
    let weld = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}))["weld"].clone();
    let weld = weld.as_str().unwrap();
    let saved = |s: &Session| s.drawing("test").unwrap().to_json().unwrap();
    let (iso_drawing, iso) = (saved(&s), symbol_items(&mut s, weld));

    run(&mut s, "drawing.set", json!({"profile": "asme_y14_5"}));
    let (asme_drawing, aws) = (saved(&s), symbol_items(&mut s, weld));
    assert_ne!(aws, iso);
    let mut shop = shop_copy(&mut s);
    let set = run(&mut s, "drawing.set", json!({"profile": shop}));
    assert_eq!((&set["profile"]["id"], &set["profile"]["weld_symbols"]), (&json!("shop"), &json!("aws_a2_4")));
    assert_eq!(run(&mut s, MANUAL_WELD_INSPECT, json!({"weld": weld}))["drawn_to"], "aws_a2_4_2020");
    assert_eq!(symbol_items(&mut s, weld), aws, "the copy draws the built-in's symbol");
    let shop_drawing = saved(&s);

    // Nothing else of the profile changes, so the sheet is drawn again for this field alone.
    shop["weld_symbols"] = json!("iso2553");
    run(&mut s, "drawing.set", json!({"profile": shop}));
    assert_eq!(run(&mut s, MANUAL_WELD_INSPECT, json!({"weld": weld}))["drawn_to"], "iso2553_2019_a");
    assert_ne!(symbol_items(&mut s, weld), aws);

    for (drawing, items) in [(shop_drawing, &aws), (asme_drawing, &aws), (iso_drawing, &iso)] {
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(saved(&s), drawing);
        assert_eq!(&symbol_items(&mut s, weld), items);
    }
}

/// A drawing 0.73.0 saved (drawing format 34, no `weld_symbols`) opens with the symbols that release
/// drew by the profile's id: AWS A2.4 with the built-in ASME profile, ISO 2553 with any other, the
/// drawing's own copy of the ASME profile included. The next save names what it shows.
#[test]
fn a_drawing_saved_by_0_73_0_keeps_its_weld_symbols() {
    let (mut s, view, top, _) = fixture();
    let weld = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}))["weld"].clone();
    let weld = weld.as_str().unwrap();
    run(&mut s, "drawing.set", json!({"profile": "asme_y14_5"}));
    let shop = shop_copy(&mut s);
    for (profile, id, drawn_to, symbols) in [
        (json!("iso_129_1"), "iso_129_1", "iso2553_2019_a", "iso2553"),
        (json!("asme_y14_5"), "asme_y14_5", "aws_a2_4_2020", "aws_a2_4"),
        (shop, "shop", "iso2553_2019_a", "iso2553"),
    ] {
        run(&mut s, "drawing.set", json!({"profile": profile}));
        let mut file: Value = serde_json::from_str(&s.drawing("test").unwrap().to_json().unwrap()).unwrap();
        file["format"] = json!(solidcraft_doc::format::DRAWING.format_string(34));
        file.as_object_mut().unwrap().remove("format_pending");
        assert!(file["drafting_profile"].as_object_mut().unwrap().remove("weld_symbols").is_some());
        let opened = Drawing::from_json(&file.to_string()).unwrap();
        assert!(opened.newer_file.is_none() && opened.load_warnings.is_empty(), "{id}");
        s.doc_mut().put_drawing(Arc::new(opened));

        let read = run(&mut s, "drawing.inspect", json!({}));
        assert_eq!((&read["profile"]["id"], &read["profile"]["weld_symbols"]), (&json!(id), &json!(symbols)));
        assert_eq!(read["profile_differs_from_library"], Value::Null, "{id}");
        assert_eq!(run(&mut s, MANUAL_WELD_INSPECT, json!({"weld": weld}))["drawn_to"], drawn_to, "{id}");
        let shown = symbol_items(&mut s, weld);
        let mut named = read["profile"].clone();
        named["weld_symbols"] = json!(if symbols == "iso2553" { "aws_a2_4" } else { "iso2553" });
        run(&mut s, "drawing.set", json!({"profile": named}));
        assert_ne!(symbol_items(&mut s, weld), shown, "{id}: the other standard draws another symbol");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(symbol_items(&mut s, weld), shown, "{id}");
        let saved: Value = serde_json::from_str(&s.drawing("test").unwrap().to_json().unwrap()).unwrap();
        assert_eq!(saved["drafting_profile"]["weld_symbols"], symbols, "{id}");
    }
}

/// RFC 0025 4.6: the profile draws the symbols, and `drawing.check` names each one that differs from
/// the design's own weld standard, changing nothing.
#[test]
fn the_check_names_weld_symbols_that_differ_from_the_designs_standard() {
    let (mut s, view, top, _) = fixture();
    let weld = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}))["weld"].clone();
    let schema = output_schema_for::<crate::schema::drawing_check::CheckResult>();
    let mismatches = |s: &mut Session| -> Vec<String> {
        let (doc, steps) = (s.doc.clone(), s.undo.len());
        let reply = run(s, "drawing.check", json!({}));
        assert!(crate::schema::tests::conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
        assert!(Arc::ptr_eq(&s.doc, &doc) && s.undo.len() == steps, "the check changes nothing");
        let findings = reply["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == "weld_standard_mismatch");
        findings
            .map(|f| {
                assert_eq!(f["object"], json!({"kind": "weld_annotation", "id": weld}));
                f["why"].as_str().unwrap().to_owned()
            })
            .collect()
    };
    let drawn_to = |s: &mut Session| run(s, MANUAL_WELD_INSPECT, json!({"weld": weld}))["drawn_to"].clone();
    assert!(mismatches(&mut s).is_empty(), "the design has no standard");

    // An AWS design on the default ISO profile: the sheet stays ISO 2553 and the check says so.
    run(&mut s, "weld.standard", json!({"standard": "aws_a2_4_2020"}));
    assert_eq!(drawn_to(&mut s), "iso2553_2019_a");
    let why = mismatches(&mut s);
    assert_eq!(why, ["it is drawn to ISO 2553 system A, as the drawing's profile says (weld_symbols), but the design's weld standard is AWS A2.4"]);
    run(&mut s, "drawing.set", json!({"profile": "asme_y14_5"}));
    assert!(mismatches(&mut s).is_empty());

    // An ISO design: the ASME profile differs, and so does the other ISO system, the symbol's own.
    run(&mut s, "weld.standard", json!({"standard": "iso2553_2019_b"}));
    let why = mismatches(&mut s);
    assert_eq!(why, ["it is drawn to AWS A2.4, as the drawing's profile says (weld_symbols), but the design's weld standard is ISO 2553 system B"]);
    run(&mut s, "drawing.set", json!({"profile": "iso_129_1"}));
    let why = mismatches(&mut s);
    assert_eq!(why, ["it is drawn to ISO 2553 system A, as the symbol says (system_b), but the design's weld standard is ISO 2553 system B"]);
    run(&mut s, MANUAL_WELD_EDIT, json!({"weld": weld, "set": {"system_b": true}}));
    assert_eq!(drawn_to(&mut s), "iso2553_2019_b");
    assert!(mismatches(&mut s).is_empty());
}

/// #40775: a view a deferred drawing holds keeps its last weld symbol when the profile changes, so
/// `drawing.check` names the standard the sheet shows, across a close and reopen too, until Update.
#[test]
fn the_check_names_the_weld_standard_a_held_view_shows() {
    let (mut s, view, top, _) = fixture();
    let weld = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}))["weld"].clone();
    let weld = weld.as_str().unwrap();
    let mismatches = |s: &mut Session| -> Vec<String> {
        let reply = run(s, "drawing.check", json!({}));
        let findings = reply["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == "weld_standard_mismatch");
        findings.map(|f| f["why"].as_str().unwrap().to_owned()).collect()
    };
    run(&mut s, "weld.standard", json!({"standard": "iso2553_2019_a"}));
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    let iso = symbol_items(&mut s, weld);
    assert!(mismatches(&mut s).is_empty());

    // The model moves on, and then the profile: the sheet still shows the ISO symbol, as designed.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "origin": [100, 0, 0], "operation": "new", "body_name": "Later"}));
    run(&mut s, "drawing.set", json!({"profile": "asme_y14_5"}));
    assert_eq!(symbol_items(&mut s, weld), iso);
    assert!(mismatches(&mut s).is_empty());

    // An AWS design: the profile draws AWS already, but the symbol on the sheet is still ISO's.
    run(&mut s, "weld.standard", json!({"standard": "aws_a2_4_2020"}));
    let held = ["it is drawn to ISO 2553 system A, as its view was last drawn, but the design's weld standard is AWS A2.4"];
    assert_eq!(mismatches(&mut s), held);
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    assert_eq!(symbol_items(&mut s, weld), iso);
    assert_eq!(mismatches(&mut s), held);

    // Updated, the sheet shows the profile's AWS symbol.
    run(&mut s, "drawing.update", json!({}));
    assert_ne!(symbol_items(&mut s, weld), iso);
    assert!(mismatches(&mut s).is_empty());
}

#[test]
fn move_delete_cascade_and_svg_dxf_export() {
    let (mut s, view, top, _) = fixture();
    let sheet_id = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let svg_before = run(&mut s, "drawing.export", json!({"sheet": sheet_id}))["svg"].as_str().unwrap().to_owned();
    let dxf_before = run(&mut s, "drawing.export", json!({"sheet": sheet_id, "format": "dxf"}))["dxf"].as_str().unwrap().to_owned();

    let added = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}));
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
    refused(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": {"face": [46, 20, 15], "end": [6, 0]}, "at": [10, 25], "weld": fillet(5.0)}));
    let added = run(
        &mut s,
        MANUAL_WELD_ADD,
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
        MANUAL_WELD_ADD,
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
    let added = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0)}));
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

/// A view copied to another sheet brings its manual weld annotations with it: each on the copy,
/// with an id of its own, the same controls, place, weld and system_b, and its original stays.
#[test]
fn a_view_copied_to_a_sheet_takes_its_manual_weld_annotations() {
    let (mut s, view, top, _) = fixture();
    let original_view = ids::decode(&view).unwrap();
    let added = run(&mut s, MANUAL_WELD_ADD, json!({"view": view, "controls": edge(top), "at": [10, 25], "weld": fillet(5.0), "system_b": true}));
    let original_id = ids::decode(added["weld"].as_str().unwrap()).unwrap();
    let sheet = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": view, "sheet": sheet}))["view"].clone();
    let copy = ids::decode(copy.as_str().unwrap()).unwrap();

    let d = s.drawing("test").unwrap().clone();
    let copied: Vec<_> = d.weld_annotations.iter().filter(|w| w.view == copy).collect();
    let [copy_weld] = &copied[..] else { panic!("expected one copy on the new view, got {copied:?}") };
    let original = d.weld_annotation(original_id).unwrap();
    assert_ne!(copy_weld.id, original_id, "the copy has an id of its own");
    assert_eq!(copy_weld.controls, original.controls);
    assert_eq!(copy_weld.at, original.at);
    assert_eq!(copy_weld.weld, original.weld);
    assert!(copy_weld.system_b, "system_b carries over to the copy");
    assert_eq!(original.view, original_view, "the original stays on its view");
    assert_eq!(d.weld_annotations.len(), 2, "the original stays");

    // The copy draws on its sheet as the original does, without a broken reference.
    let check = run(&mut s, "drawing.check", json!({}));
    assert!(
        !check["findings"].as_array().unwrap().iter().any(|f| f["object"]["id"] == ids::encode(copy_weld.id)),
        "the copied weld annotation resolves cleanly: {check}"
    );

    // One undo takes the copy and its weld annotation back out.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}
