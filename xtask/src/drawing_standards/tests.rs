//! Unit tests for `cargo xtask drawing-standards`: good and bad sheets for every rule, spatial
//! index equivalence, export validation, and report serialization.

use serde_json::{Value, json};

use super::rules::{ExportFiles, Finding, evaluate, is_preferred_scale};
use super::scene::{SegIndex, SheetBundle, Standard, dist_to_segment};
use super::{check_bundle, format_readable};

fn parse_bundle(v: Value) -> SheetBundle {
    serde_json::from_value(v).expect("valid synthetic sheet bundle")
}

fn base_font() -> Value {
    json!({
        "id": [1, 2, 3],
        "metrics": { "cap_height": 1000.0 }
    })
}

fn base_title_block(arcs: usize) -> Value {
    let mut items: Vec<Value> = [
        "Title",
        "Identification number",
        "Created by",
        "Sheet",
        "Material",
        "Finish",
        "Document type",
        "General tolerances",
        "UNLESS OTHERWISE SPECIFIED, DIMENSIONS ARE IN MILLIMETRES",
        "linear ±0.2 mm, angles ±0.5°",
        "X.X ±0.2  X.XX ±0.1",
    ]
    .iter()
    .map(|t| json!({ "kind": "text", "text": t, "font": [1, 2, 3], "scale": 0.003 }))
    .collect();
    let segs: Vec<Value> = (0..arcs).map(|_| json!({ "type": "arc" })).collect();
    items.push(json!({ "kind": "stroke", "width_mm": 0.35, "path": segs }));
    json!({ "kind": "title_block", "object": 1, "items": items })
}

fn make_bundle(size: [f64; 2], extra_groups: Vec<Value>, tb_arcs: Option<usize>) -> SheetBundle {
    let mut groups = extra_groups;
    if let Some(arcs) = tb_arcs {
        groups.push(base_title_block(arcs));
    }
    parse_bundle(json!({
        "sheet": "Sheet 1",
        "scene": {
            "size_mm": size,
            "groups": groups,
            "fonts": [base_font()]
        },
        "objects": [],
        "views": []
    }))
}

fn text_group(kind: &str, text: &str, extra: Value) -> Value {
    let mut item = json!({ "kind": "text", "text": text, "font": [1, 2, 3], "scale": 0.0035 });
    if let (Some(dst), Some(src)) = (item.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    json!({ "kind": kind, "object": 7, "items": [item] })
}

fn has_rule(findings: &[Finding], rule_id: &str) -> bool {
    findings.iter().any(|f| f.rule_id == rule_id)
}

fn rule_ids(bundle: &SheetBundle, standard: Standard) -> Vec<String> {
    evaluate(bundle, standard, &ExportFiles::default()).into_iter().map(|f| f.rule_id).collect()
}

fn assert_pair(name: &str, bad: &SheetBundle, good: &SheetBundle, standard: Standard, rule_id: &str) {
    let bf = evaluate(bad, standard, &ExportFiles::default());
    let gf = evaluate(good, standard, &ExportFiles::default());
    assert!(
        has_rule(&bf, rule_id),
        "{name}: expected rule `{rule_id}` to fire on bad sheet, got {:?}",
        bf.iter().map(|f| &f.rule_id).collect::<Vec<_>>()
    );
    assert!(
        !has_rule(&gf, rule_id),
        "{name}: expected rule `{rule_id}` to stay quiet on good sheet, got {:?}",
        gf.iter().filter(|f| f.rule_id == rule_id).collect::<Vec<_>>()
    );
}

#[test]
fn sheet_size_and_text_heights() {
    // Rule 1: sheet size.
    assert_pair(
        "sheet size",
        &make_bundle([400.0, 300.0], vec![], Some(2)),
        &make_bundle([420.0, 297.0], vec![], Some(2)),
        Standard::Iso,
        "sheet_size",
    );

    // Rule 2: title-block title height (>= 6 mm on A1/A0, >= 3 mm on A3).
    let bad_title = make_bundle([841.0, 594.0], vec![text_group("title_block", "BRACKET", json!({ "role": "title", "scale": 0.004 }))], None);
    let good_title = make_bundle([841.0, 594.0], vec![text_group("title_block", "BRACKET", json!({ "role": "title", "scale": 0.006 }))], None);
    assert_pair("title height on A1", &bad_title, &good_title, Standard::Asme, "title_block_title_height");

    // Rule 3: view label height (6 mm ASME).
    assert_pair(
        "view label height",
        &make_bundle([431.8, 279.4], vec![text_group("view_label", "SECTION A-A", json!({ "scale": 0.0045 }))], Some(2)),
        &make_bundle([431.8, 279.4], vec![text_group("view_label", "SECTION A-A", json!({ "scale": 0.006 }))], Some(2)),
        Standard::Asme,
        "view_label_height",
    );

    // Rule 4: border zone label height (6 mm ASME); sheet-size labels like "ANSI B" are not zone labels.
    assert_pair(
        "zone label height",
        &make_bundle([431.8, 279.4], vec![text_group("drawing_border", "A1", json!({ "scale": 0.0025 }))], Some(2)),
        &make_bundle(
            [431.8, 279.4],
            vec![text_group("drawing_border", "A1", json!({ "scale": 0.006 })), text_group("drawing_border", "ANSI B", json!({ "scale": 0.0025 }))],
            Some(2),
        ),
        Standard::Asme,
        "zone_label_height",
    );

    // Rule 5: title-block text >= 2.5 mm.
    assert_pair(
        "title-block text height",
        &make_bundle([420.0, 297.0], vec![text_group("title_block", "Material", json!({ "scale": 0.002 }))], None),
        &make_bundle([420.0, 297.0], vec![text_group("title_block", "Material", json!({ "scale": 0.0025 }))], None),
        Standard::Iso,
        "title_block_text_height",
    );

    // Rule 6: dimension text >= 3.0 mm.
    assert_pair(
        "dimension text height",
        &make_bundle([420.0, 297.0], vec![text_group("dimension", "25", json!({ "scale": 0.002 }))], Some(2)),
        &make_bundle([420.0, 297.0], vec![text_group("dimension", "25", json!({ "scale": 0.0035 }))], Some(2)),
        Standard::Iso,
        "text_height",
    );

    // Rule 7: dimension text height consistency.
    assert_pair(
        "dimension text height consistency",
        &make_bundle(
            [420.0, 297.0],
            vec![text_group("dimension", "25", json!({ "scale": 0.0035 })), text_group("dimension", "50", json!({ "scale": 0.005 }))],
            Some(2),
        ),
        &make_bundle(
            [420.0, 297.0],
            vec![text_group("dimension", "25", json!({ "scale": 0.0035 })), text_group("dimension", "50", json!({ "scale": 0.0035 }))],
            Some(2),
        ),
        Standard::Iso,
        "text_height_consistency",
    );
}

#[test]
fn title_block_notes_and_revisions() {
    // Rule 8: units note (including explicit UNITS title-block cell).
    assert_pair(
        "units note",
        &make_bundle([420.0, 297.0], vec![text_group("note", "BREAK ALL SHARP EDGES", json!({}))], None),
        &make_bundle([420.0, 297.0], vec![text_group("note", "DIMENSIONS ARE IN MILLIMETRES", json!({}))], None),
        Standard::Iso,
        "units_note",
    );
    assert!(
        !rule_ids(&make_bundle([420.0, 297.0], vec![text_group("title_block", "UNITS: MM", json!({}))], None), Standard::Iso)
            .contains(&"units_note".to_string()),
        "explicit UNITS: MM cell should satisfy units_note"
    );

    // Rule 9: required title-block fields.
    assert_pair(
        "title block fields",
        &make_bundle([420.0, 297.0], vec![text_group("title_block", "Title", json!({}))], None),
        &make_bundle([420.0, 297.0], vec![], Some(2)),
        Standard::Iso,
        "title_block_fields",
    );

    // Rule 11: projection symbol.
    assert_pair(
        "projection symbol",
        &make_bundle([420.0, 297.0], vec![], Some(0)),
        &make_bundle([420.0, 297.0], vec![], Some(2)),
        Standard::Iso,
        "projection_symbol",
    );

    // Rule 66: ASME inch decimal-keyed tolerance block (ASME Y14.5-2018 §1.6.2); metric ASME
    // (§1.6.1) omits trailing zeros on whole numbers and allows a uniform linear+angular note.
    let uniform_tol = make_bundle(
        [431.8, 279.4],
        vec![json!({
            "kind": "title_block",
            "items": [
                { "kind": "text", "text": "Material Finish Sheet Created by Identification Document type Unless stated: linear ±0.2 mm, angles ±0.5°" },
                { "kind": "stroke", "width_mm": 0.35, "path": [{ "type": "arc" }, { "type": "arc" }] }
            ]
        })],
        None,
    );
    assert_pair(
        "ASME inch decimal-keyed tolerance",
        &uniform_tol,
        &make_bundle([431.8, 279.4], vec![], Some(2)),
        Standard::AsmeInch,
        "asme_general_tolerance_keyed",
    );
    assert!(
        !rule_ids(&uniform_tol, Standard::Asme).contains(&"asme_general_tolerance_keyed".to_string()),
        "metric ASME with uniform linear+angular general tolerance should not require decimal-place keying"
    );

    // Rules 10, 12, 101: sheet n of N, filled title/number, revision rows.
    let bad_info = parse_bundle(json!({
        "sheet": "Sheet 1",
        "scene": { "size_mm": [420.0, 297.0], "groups": [base_title_block(2)], "fonts": [base_font()] },
        "drawing_info": {
            "sheets": [{
                "title_block_cells": [
                    { "name": "Sheet", "text": "1" },
                    { "name": "Title", "text": "" },
                    { "name": "Identification number", "text": "P-1" }
                ]
            }],
            "revisions": {
                "rows": [
                    { "revision": "I", "description": "See ECO", "date": "2026-12-03", "designer": "eng" }
                ]
            }
        }
    }));
    let good_info = parse_bundle(json!({
        "sheet": "Sheet 1",
        "scene": { "size_mm": [420.0, 297.0], "groups": [base_title_block(2)], "fonts": [base_font()] },
        "drawing_info": {
            "sheets": [{
                "title_block_cells": [
                    { "name": "Sheet", "text": "1/1" },
                    { "name": "Title", "text": "Bracket" },
                    { "name": "Identification number", "text": "P-1" }
                ]
            }],
            "revisions": {
                "rows": [
                    { "revision": "A", "description": "Moved mounting hole 2 mm", "date": "2026-12-03", "designer": "eng" }
                ]
            }
        }
    }));
    assert_pair("sheet number", &bad_info, &good_info, Standard::Iso, "sheet_number");
    assert_pair("title filled", &bad_info, &good_info, Standard::Iso, "title_block_filled");
    assert_pair("revision description", &bad_info, &good_info, Standard::Iso, "revision_description");
    assert_pair("revision letter", &bad_info, &good_info, Standard::Iso, "revision_letter");
}

#[test]
fn views_projection_alignment_labels_and_scales() {
    // Rule 21: preferred scales.
    assert!(is_preferred_scale("1:2"));
    assert!(is_preferred_scale("5:1"));
    assert!(!is_preferred_scale("1:3"));
    assert!(!is_preferred_scale("3:4"));

    let mut bad_scale = make_bundle([420.0, 297.0], vec![], Some(2));
    bad_scale.scale = Some("1:3".to_string());
    let mut good_scale = make_bundle([420.0, 297.0], vec![], Some(2));
    good_scale.scale = Some("1:2".to_string());
    assert_pair("preferred scale", &bad_scale, &good_scale, Standard::Iso, "preferred_scale");

    // Rules 14, 15, 18, 19: third-angle top view must sit ABOVE front and align horizontally.
    let bad_views = parse_bundle(json!({
        "sheet": "Sheet 1",
        "scene": { "size_mm": [431.8, 279.4], "groups": [base_title_block(2)], "fonts": [base_font()] },
        "roles": { "view": "v_front" },
        "objects": [
            { "object": "v_front", "kind": "view", "boundary_mm": { "min": [50.0, 100.0], "max": [150.0, 160.0] } },
            { "object": "v_top", "kind": "view", "boundary_mm": { "min": [60.0, 20.0], "max": [160.0, 80.0] } }
        ],
        "views": [
            { "view": "v_front" },
            { "view": "v_top" },
            { "view": "v_sec" }
        ],
        "view_info": {
            "v_front": { "kind": "base", "direction": { "direction": [0.0, 0.0, -1.0], "x": [1.0, 0.0, 0.0], "y": [0.0, 1.0, 0.0] } },
            "v_top": { "kind": "projected", "parent": "v_front", "direction": { "direction": [0.0, -1.0, 0.0], "x": [1.0, 0.0, 0.0], "y": [0.0, 0.0, 1.0] } },
            "v_sec": { "kind": "section", "parent": "v_front" }
        }
    }));
    let good_views = parse_bundle(json!({
        "sheet": "Sheet 1",
        "scene": { "size_mm": [431.8, 279.4], "groups": [base_title_block(2)], "fonts": [base_font()] },
        "roles": { "view": "v_front" },
        "objects": [
            { "object": "v_front", "kind": "view", "boundary_mm": { "min": [50.0, 100.0], "max": [150.0, 160.0] } },
            { "object": "v_top", "kind": "view", "boundary_mm": { "min": [50.0, 180.0], "max": [150.0, 240.0] } }
        ],
        "views": [
            { "view": "v_front" },
            { "view": "v_top" },
            { "view": "v_sec", "label": { "drawn": true } }
        ],
        "view_info": {
            "v_front": { "kind": "base", "direction": { "direction": [0.0, 0.0, -1.0], "x": [1.0, 0.0, 0.0], "y": [0.0, 1.0, 0.0] } },
            "v_top": { "kind": "projected", "parent": "v_front", "direction": { "direction": [0.0, -1.0, 0.0], "x": [1.0, 0.0, 0.0], "y": [0.0, 0.0, 1.0] } },
            "v_sec": { "kind": "section", "parent": "v_front" }
        }
    }));
    assert_pair("view position", &bad_views, &good_views, Standard::Asme, "view_position");
    assert_pair("view alignment", &bad_views, &good_views, Standard::Asme, "view_alignment");
    assert_pair("section label", &bad_views, &good_views, Standard::Asme, "view_label");
    assert_pair("moved view label", &bad_views, &good_views, Standard::Asme, "view_moved_label");

    // Rule 20: detail view label includes scale.
    assert_pair(
        "detail scale",
        &make_bundle([420.0, 297.0], vec![text_group("view_label", "DETAIL A", json!({ "scale": 0.006 }))], Some(2)),
        &make_bundle([420.0, 297.0], vec![text_group("view_label", "DETAIL A (3:1)", json!({ "scale": 0.006 }))], Some(2)),
        Standard::Iso,
        "detail_scale",
    );
}

#[test]
fn lines_patterns_and_sections() {
    // Rule 23-24: line pair (one thin width, >= 2x ratio, ASME 0.6/0.3 minimums).
    let bad_thin = make_bundle(
        [420.0, 297.0],
        vec![
            json!({ "kind": "view", "items": [{ "kind": "stroke", "width_mm": 0.5, "path": [] }] }),
            json!({ "kind": "dimension", "items": [{ "kind": "stroke", "width_mm": 0.25, "path": [] }] }),
            json!({ "kind": "centre_mark", "items": [{ "kind": "stroke", "width_mm": 0.18, "path": [] }] }),
        ],
        Some(2),
    );
    let good_thin = make_bundle(
        [420.0, 297.0],
        vec![
            json!({ "kind": "view", "items": [{ "kind": "stroke", "width_mm": 0.7, "path": [] }] }),
            json!({ "kind": "dimension", "items": [{ "kind": "stroke", "width_mm": 0.35, "path": [] }] }),
            json!({ "kind": "centre_mark", "items": [{ "kind": "stroke", "width_mm": 0.35, "path": [] }] }),
        ],
        Some(2),
    );
    assert_pair("thin line consistency", &bad_thin, &good_thin, Standard::Iso, "line_pair_thin_consistency");
    // Exact ASME Y14.2 inch weights (0.032 in = 0.813 mm thick, 0.016 in = 0.406 mm thin) pass.
    let asme_inch_weights = make_bundle(
        [431.8, 279.4],
        vec![
            json!({ "kind": "view", "items": [{ "kind": "stroke", "width_mm": 0.813, "path": [] }] }),
            json!({ "kind": "dimension", "items": [{ "kind": "stroke", "width_mm": 0.406, "path": [] }] }),
        ],
        Some(2),
    );
    assert!(
        !rule_ids(&asme_inch_weights, Standard::AsmeInch).contains(&"line_pair_asme_weights".to_string()),
        "ASME Y14.2 0.032/0.016 in line weights should satisfy line_pair_asme_weights"
    );

    // Rule 25: ISO 128-20 §3.2 line width series (accepts ISO 5456-2 h/20 = 0.175 & 0.125 mm within ±5%).
    assert_pair(
        "ISO line width series",
        &make_bundle([420.0, 297.0], vec![json!({ "kind": "view", "items": [{ "kind": "stroke", "width_mm": 0.3, "path": [] }] })], Some(2)),
        &make_bundle([420.0, 297.0], vec![json!({ "kind": "view", "items": [{ "kind": "stroke", "width_mm": 0.35, "path": [] }] })], Some(2)),
        Standard::Iso,
        "iso_line_width",
    );
    assert_pair(
        "ISO 5456-2 projection symbol centreline width (0.175/0.125 mm within ±5% of 0.18/0.13)",
        &make_bundle([420.0, 297.0], vec![json!({ "kind": "title_block", "items": [{ "kind": "stroke", "width_mm": 0.42, "path": [] }] })], Some(2)),
        &make_bundle(
            [420.0, 297.0],
            vec![json!({ "kind": "title_block", "items": [
                { "kind": "stroke", "width_mm": 0.175, "path": [] },
                { "kind": "stroke", "width_mm": 0.125, "path": [] }
            ] })],
            Some(2),
        ),
        Standard::Iso,
        "iso_line_width",
    );

    // Rule 26: hidden line dashes >= gaps.
    assert_pair(
        "hidden line pattern",
        &make_bundle(
            [420.0, 297.0],
            vec![json!({ "kind": "view", "items": [{ "kind": "stroke", "width_mm": 0.35, "pattern": { "lengths_mm": [1.0, 3.0] }, "path": [] }] })],
            Some(2),
        ),
        &make_bundle(
            [420.0, 297.0],
            vec![json!({ "kind": "view", "items": [{ "kind": "stroke", "width_mm": 0.35, "pattern": { "lengths_mm": [3.0, 1.5] }, "path": [] }] })],
            Some(2),
        ),
        Standard::Iso,
        "hidden_line_pattern",
    );

    // Rule 27: centre line long-short pattern.
    assert_pair(
        "centre line pattern",
        &make_bundle(
            [420.0, 297.0],
            vec![
                json!({ "kind": "centre_mark", "items": [{ "kind": "stroke", "width_mm": 0.25, "pattern": { "lengths_mm": [3.0, 1.0] }, "path": [] }] }),
            ],
            Some(2),
        ),
        &make_bundle(
            [420.0, 297.0],
            vec![
                json!({ "kind": "centre_mark", "items": [{ "kind": "stroke", "width_mm": 0.25, "pattern": { "lengths_mm": [3.6, 0.54, 0.18, 0.54] }, "path": [] }] }),
            ],
            Some(2),
        ),
        Standard::Iso,
        "centre_line_pattern",
    );

    // Rule 28: phantom line on part itself.
    assert_pair(
        "phantom line",
        &make_bundle(
            [420.0, 297.0],
            vec![
                json!({ "kind": "view", "items": [{ "kind": "stroke", "width_mm": 0.35, "pattern": { "lengths_mm": [6.0, 1.0, 1.0, 1.0, 1.0, 1.0] }, "path": [] }] }),
            ],
            Some(2),
        ),
        &make_bundle(
            [420.0, 297.0],
            vec![
                json!({ "kind": "view", "adjacent": true, "items": [{ "kind": "stroke", "width_mm": 0.35, "pattern": { "lengths_mm": [6.0, 1.0, 1.0, 1.0, 1.0, 1.0] }, "path": [] }] }),
            ],
            Some(2),
        ),
        Standard::Iso,
        "phantom_line",
    );

    // Rules 32 & 33: cutting plane heaviest, section hatch thin.
    let bad_sec = make_bundle(
        [420.0, 297.0],
        vec![
            json!({ "kind": "view", "items": [{ "kind": "stroke", "width_mm": 0.7, "path": [] }] }),
            json!({ "kind": "cutting_plane", "items": [{ "kind": "stroke", "width_mm": 0.35, "path": [] }] }),
            json!({ "kind": "hatch", "items": [{ "kind": "stroke", "width_mm": 0.5, "path": [] }] }),
        ],
        Some(2),
    );
    let good_sec = make_bundle(
        [420.0, 297.0],
        vec![
            json!({ "kind": "view", "items": [{ "kind": "stroke", "width_mm": 0.7, "path": [] }] }),
            json!({ "kind": "cutting_plane", "items": [{ "kind": "stroke", "width_mm": 0.7, "path": [] }] }),
            json!({ "kind": "hatch", "items": [{ "kind": "stroke", "width_mm": 0.35, "path": [] }] }),
        ],
        Some(2),
    );
    assert_pair("cutting plane weight", &bad_sec, &good_sec, Standard::Iso, "cutting_plane_weight");
    assert_pair("section hatch weight", &bad_sec, &good_sec, Standard::Iso, "section_lining_weight");
}

#[test]
fn geometry_rules_and_seg_index() {
    let outline = json!({
        "kind": "view",
        "object": 10,
        "items": [{ "kind": "stroke", "width_mm": 0.7, "path": [{ "type": "line", "a": [0.0, 0.0], "b": [100.0, 0.0] }] }]
    });
    let hidden = json!({
        "kind": "view",
        "object": 11,
        "items": [{ "kind": "stroke", "width_mm": 0.35, "pattern": { "lengths_mm": [3.0, 1.5] }, "path": [{ "type": "line", "a": [0.0, 50.0], "b": [100.0, 50.0] }] }]
    });
    let mk_geo = |groups: Vec<Value>| {
        parse_bundle(json!({
            "sheet": "Sheet 1",
            "scene": { "size_mm": [431.8, 279.4], "groups": groups, "fonts": [base_font()] },
            "dim_kinds": { "7": "overall" }
        }))
    };
    let dim_group = |a: [f64; 2], b: [f64; 2], fill_tip: Option<[f64; 2]>| {
        let mut items = vec![json!({ "kind": "stroke", "width_mm": 0.35, "path": [{ "type": "line", "a": a, "b": b }] })];
        if let Some(tip) = fill_tip {
            // Real drawing.scene encodes fills as { region: { outer: { segs: [...] }, holes: [] } }.
            items.push(json!({
                "kind": "fill",
                "region": {
                    "outer": {
                        "segs": [
                            { "type": "line", "a": tip, "b": [tip[0] + 1.0, tip[1] + 3.0] },
                            { "type": "line", "a": [tip[0] + 1.0, tip[1] + 3.0], "b": [tip[0] - 1.0, tip[1] + 3.0] },
                            { "type": "line", "a": [tip[0] - 1.0, tip[1] + 3.0], "b": tip }
                        ]
                    },
                    "holes": []
                }
            }));
        }
        json!({ "kind": "dimension", "object": 7, "items": items })
    };

    // Rule 29: extension gap.
    assert_pair(
        "extension gap",
        &mk_geo(vec![outline.clone(), dim_group([10.0, 0.0], [10.0, 20.0], None)]),
        &mk_geo(vec![outline.clone(), dim_group([10.0, 1.5], [10.0, 20.0], None)]),
        Standard::Asme,
        "extension_gap",
    );

    // Rule 43: dimension arrowhead on object outline (tested with real Region2 fill structure).
    assert_pair(
        "dimension to object",
        &mk_geo(vec![outline.clone(), dim_group([10.0, 20.0], [10.0, 30.0], Some([10.0, 0.0]))]),
        &mk_geo(vec![outline.clone(), dim_group([10.0, 20.0], [10.0, 30.0], Some([10.0, 25.0]))]),
        Standard::Asme,
        "dimension_to_object",
    );

    // Rule 31: dimension to hidden line.
    assert_pair(
        "dimension to hidden",
        &mk_geo(vec![outline.clone(), hidden.clone(), dim_group([10.0, 50.1], [10.0, 70.0], None)]),
        &mk_geo(vec![outline.clone(), hidden, dim_group([10.0, 70.0], [10.0, 80.0], None)]),
        Standard::Asme,
        "hidden_dimension",
    );

    // Rule 30: leader angle.
    assert_pair(
        "leader angle",
        &mk_geo(vec![
            outline.clone(),
            json!({ "kind": "note", "items": [{ "kind": "stroke", "path": [{ "type": "line", "a": [0.0, 10.0], "b": [20.0, 10.0] }] }] }),
        ]),
        &mk_geo(vec![
            outline,
            json!({ "kind": "note", "items": [{ "kind": "stroke", "path": [{ "type": "line", "a": [0.0, 10.0], "b": [20.0, 25.0] }] }] }),
        ]),
        Standard::Asme,
        "leader_angle",
    );

    // SegIndex equivalence against brute force across diagonal, short, and long segments.
    let lines = vec![vec![[0.0, 0.0], [120.0, 85.0]], vec![[10.0, 50.0], [10.0, 90.0]], vec![[200.0, 10.0], [205.0, 12.0], [210.0, 8.0]]];
    let idx = SegIndex::build(&lines, 1.0);
    for ix in -5..220 {
        if ix % 7 != 0 {
            continue;
        }
        for iy in -5..100 {
            if iy % 7 != 0 {
                continue;
            }
            let pt = [ix as f64 + 0.3, iy as f64 + 0.7];
            for tol in [0.05, 0.5, 2.0] {
                let brute = lines.iter().any(|l| l.windows(2).any(|w| dist_to_segment(pt, w[0], w[1]) <= tol));
                assert_eq!(idx.near(pt, tol), brute, "SegIndex mismatch at {pt:?} tol={tol}");
            }
        }
    }
}

#[test]
fn dimension_formatting_tolerances_and_annotations() {
    let dim_sheet = |text: &str, extra: Value| make_bundle([420.0, 297.0], vec![text_group("dimension", text, extra)], Some(2));
    let kind_sheet = |kind: &str, text: &str, extra: Value| make_bundle([420.0, 297.0], vec![text_group(kind, text, extra)], Some(2));

    assert_pair("reference with tolerance", &dim_sheet("(25 ±0.1)", json!({})), &dim_sheet("(25)", json!({})), Standard::Iso, "reference_tolerance");
    assert_pair(
        "process words",
        &kind_sheet("note", "DRILL Ø6", json!({})),
        &kind_sheet("note", "Ø6 THRU", json!({})),
        Standard::Iso,
        "process_method",
    );
    assert_pair(
        "ASME horizontal text",
        &dim_sheet("12.5", json!({ "angle": std::f64::consts::FRAC_PI_2 })),
        &dim_sheet("12.5", json!({ "angle": 0.0 })),
        Standard::Asme,
        "text_direction",
    );
    assert_pair("metric leading zero", &dim_sheet(".5", json!({})), &dim_sheet("0.5", json!({})), Standard::Asme, "metric_leading_zero");
    assert_pair("metric trailing zeros", &dim_sheet("100.00", json!({})), &dim_sheet("100", json!({})), Standard::Asme, "metric_trailing_zeros");
    assert_pair("metric trailing zeros comma", &dim_sheet("100,00", json!({})), &dim_sheet("100", json!({})), Standard::Iso, "metric_trailing_zeros");
    assert!(
        !rule_ids(&dim_sheet("45.00-45.25", json!({})), Standard::Asme).contains(&"metric_trailing_zeros".to_string()),
        "metric limit dimension must keep matching decimal places (ASME Y14.5 §2.2)"
    );
    assert!(
        !rule_ids(&dim_sheet("25.0° ±0.4°", json!({})), Standard::Asme).contains(&"metric_trailing_zeros".to_string()),
        "toleranced angle must keep matching decimal places (ASME Y14.5 §1.6.4)"
    );
    assert_pair("inch leading zero", &dim_sheet("0.50", json!({})), &dim_sheet(".50", json!({})), Standard::AsmeInch, "inch_leading_zero");
    assert_pair(
        "inch tolerance decimals",
        &dim_sheet(".500 ±.01", json!({})),
        &dim_sheet(".500 ±.010", json!({})),
        Standard::AsmeInch,
        "inch_tolerance_decimals",
    );
    assert_pair("ISO decimal comma", &dim_sheet("5.25", json!({})), &dim_sheet("5,25", json!({})), Standard::Iso, "iso_decimal_comma");
    assert_pair("symbol spacing", &dim_sheet("Ø 6", json!({})), &dim_sheet("Ø6", json!({})), Standard::Iso, "symbol_spacing");
    assert_pair("symbol after value", &dim_sheet("6 Ø", json!({})), &dim_sheet("Ø6", json!({})), Standard::Iso, "symbol_order");
    assert_pair("nX spacing", &dim_sheet("4XØ6", json!({})), &dim_sheet("4X Ø6", json!({})), Standard::Iso, "repeat_format");
    assert_pair(
        "not to scale",
        &dim_sheet("25", json!({ "not_to_scale": true })),
        &dim_sheet("25", json!({ "not_to_scale": true, "underline": true })),
        Standard::Iso,
        "not_to_scale",
    );
    assert_pair("angle leading zero", &dim_sheet(".5°", json!({})), &dim_sheet("0.5°", json!({})), Standard::Iso, "angle_format");
    assert_pair("implied zero", &dim_sheet("0.00", json!({})), &dim_sheet("0", json!({})), Standard::Iso, "implied_zero_or_90");
    assert_pair("implied 90 deg", &dim_sheet("90°", json!({})), &dim_sheet("45°", json!({})), Standard::Iso, "implied_zero_or_90");
    // Cone included angle (e.g. 90° chamfer / countersink) is not an implied orthographic 90°.
    let cone_90 = parse_bundle(json!({
        "sheet": "Sheet 1",
        "scene": {
            "size_mm": [420.0, 297.0],
            "groups": [
                base_title_block(2),
                { "kind": "dimension", "object": "dcone", "items": [{ "kind": "text", "text": "90.00°", "scale": 0.0035 }] }
            ],
            "fonts": [base_font()]
        },
        "dim_kinds": { "dcone": "cone" }
    }));
    assert!(
        !rule_ids(&cone_90, Standard::Asme).contains(&"implied_zero_or_90".to_string()),
        "cone included 90° angle (e.g. 45° chamfer/countersink) must not trigger implied_zero_or_90"
    );
    assert_pair(
        "gauge format",
        &kind_sheet("note", "16 GA STEEL", json!({})),
        &kind_sheet("note", "1.52 (16 GA) STEEL", json!({})),
        Standard::Iso,
        "gauge_format",
    );
    assert_pair("limits order", &dim_sheet("25.2-25.0", json!({})), &dim_sheet("25.0-25.2", json!({})), Standard::Iso, "limits_order");
    assert_pair("unilateral zero", &dim_sheet("25 +0.2/-0.00", json!({})), &dim_sheet("25 +0.2/0", json!({})), Standard::Iso, "unilateral_zero");
    assert_pair(
        "tolerance decimals",
        &dim_sheet("25 +0.20/-0.1", json!({})),
        &dim_sheet("25 +0.20/-0.10", json!({})),
        Standard::Iso,
        "tolerance_decimals",
    );
    assert_pair("inch fit class", &dim_sheet("1.000 H8/f7", json!({})), &dim_sheet("1.000 RC4", json!({})), Standard::AsmeInch, "inch_fit_class");
    assert_pair("metric fit order", &dim_sheet("40f7/H8", json!({})), &dim_sheet("40H8/f7", json!({})), Standard::Iso, "metric_fit_order");
    assert_pair(
        "inch thread form",
        &kind_sheet("thread_callout", "1/4 UNC 20", json!({})),
        &kind_sheet("thread_callout", "1/4-20 UNC-2A", json!({})),
        Standard::Iso,
        "inch_thread_format",
    );
    assert_pair(
        "metric pitch",
        &kind_sheet("thread_callout", "M6-6H", json!({})),
        &kind_sheet("thread_callout", "M6x1-6H", json!({})),
        Standard::Asme,
        "metric_thread_pitch",
    );
    assert_pair(
        "hole callout order",
        &kind_sheet("hole_callout", "6 ↧", json!({})),
        &kind_sheet("hole_callout", "↧6", json!({})),
        Standard::Asme,
        "hole_callout_symbol_order",
    );

    // Chain length > 2 (rule 44).
    let bad_chain = parse_bundle(json!({
        "sheet": "Sheet 1",
        "scene": { "size_mm": [420.0, 297.0], "groups": [
            { "kind": "dimension", "object": 9, "items": [{ "kind": "text", "text": "10" }, { "kind": "text", "text": "10" }, { "kind": "text", "text": "10" }] },
            base_title_block(2)
        ], "fonts": [base_font()] },
        "dim_kinds": { "9": "chain" }
    }));
    let good_chain = parse_bundle(json!({
        "sheet": "Sheet 1",
        "scene": { "size_mm": [420.0, 297.0], "groups": [
            { "kind": "dimension", "object": 9, "items": [{ "kind": "text", "text": "10" }, { "kind": "text", "text": "10" }] },
            base_title_block(2)
        ], "fonts": [base_font()] },
        "dim_kinds": { "9": "chain" }
    }));
    assert_pair("chain length", &bad_chain, &good_chain, Standard::Iso, "chain_length");
}

#[test]
fn gdt_surface_texture_coordinates_and_welds() {
    let kind_sheet = |kind: &str, text: &str, extra: Value| make_bundle([420.0, 297.0], vec![text_group(kind, text, extra)], Some(2));

    assert_pair("datum letter", &kind_sheet("datum", "O", json!({})), &kind_sheet("datum", "B", json!({})), Standard::Iso, "datum_letter");
    assert_pair(
        "datum on axis",
        &kind_sheet("datum", "A", json!({ "attached_to": "centre_line" })),
        &kind_sheet("datum", "A", json!({ "attached_to": "face" })),
        Standard::Iso,
        "datum_on_axis",
    );
    assert_pair(
        "FCF structure",
        &kind_sheet("gdt", "0.1|⌖|A", json!({})),
        &kind_sheet("gdt", "⌖|Ø0.1|A|B", json!({})),
        Standard::Iso,
        "fcf_structure",
    );
    assert_pair(
        "2018 symbols",
        &kind_sheet("gdt", "◎|0.1|A", json!({})),
        &kind_sheet("gdt", "⌖|Ø0.1|A", json!({})),
        Standard::Iso,
        "gdt_2018_symbols",
    );
    assert_pair(
        "form no datum",
        &kind_sheet("gdt", "⏥|0.05|A", json!({})),
        &kind_sheet("gdt", "⏥|0.05", json!({})),
        Standard::Iso,
        "gdt_form_no_datum",
    );
    assert_pair(
        "orientation datum",
        &kind_sheet("gdt", "⟂|0.05", json!({})),
        &kind_sheet("gdt", "⟂|0.05|A", json!({})),
        Standard::Iso,
        "gdt_requires_datum",
    );
    assert_pair(
        "runout no modifier",
        &kind_sheet("gdt", "↗|0.05Ⓜ|A", json!({})),
        &kind_sheet("gdt", "↗|0.05|A", json!({})),
        Standard::Iso,
        "gdt_runout_modifier",
    );
    assert_pair(
        "MMC non-FOS",
        &kind_sheet("gdt", "⏥|0.05Ⓜ", json!({})),
        &kind_sheet("gdt", "⌖|Ø0.1Ⓜ|A", json!({})),
        Standard::Iso,
        "gdt_material_modifier",
    );
    assert_pair(
        "modifier order",
        &kind_sheet("gdt", "⌖|Ø0.1ⓅⓂ|A", json!({})),
        &kind_sheet("gdt", "⌖|Ø0.1ⓂⓅ|A", json!({})),
        Standard::Iso,
        "gdt_modifier_order",
    );
    assert_pair(
        "gear diameter",
        &kind_sheet("gdt", "↗|0.05|A GEAR", json!({})),
        &kind_sheet("gdt", "↗|0.05|A GEAR PITCH DIA", json!({})),
        Standard::Iso,
        "gdt_gear_spline_dia",
    );
    assert_pair(
        "datum target label",
        &kind_sheet("datum_target", "Ø6|A", json!({})),
        &kind_sheet("datum_target", "Ø6|A1", json!({})),
        Standard::Iso,
        "datum_target_label",
    );
    assert_pair(
        "between letters",
        &kind_sheet("gdt", "⌓|0.2|A ↔", json!({})),
        &kind_sheet("gdt", "⌓|0.2|A|C↔D", json!({})),
        Standard::Iso,
        "gdt_between_letters",
    );

    // Rule 81: basic dims for position.
    let bad_basic = make_bundle([420.0, 297.0], vec![text_group("gdt", "⌖|Ø0.1|A", json!({}))], Some(2));
    let good_basic =
        make_bundle([420.0, 297.0], vec![text_group("gdt", "⌖|Ø0.1|A", json!({})), text_group("dimension", "25", json!({ "basic": true }))], Some(2));
    assert_pair("basic dims", &bad_basic, &good_basic, Standard::Iso, "gdt_basic_dims");

    // Surface texture rules 89-90, 92, 93, 94, 95.
    assert_pair(
        "lay symbol",
        &kind_sheet("surface_texture", "Ra 1.6 LAY Z", json!({})),
        &kind_sheet("surface_texture", "Ra 1.6 LAY ⊥", json!({})),
        Standard::Iso,
        "surface_texture_lay",
    );
    assert_pair(
        "texture units",
        &kind_sheet("surface_texture", "63 µIN", json!({})),
        &kind_sheet("surface_texture", "Ra 1.6", json!({})),
        Standard::Iso,
        "surface_texture_units",
    );
    assert_pair(
        "texture value",
        &kind_sheet("surface_texture", "✓", json!({})),
        &kind_sheet("surface_texture", "Ra 3.2", json!({})),
        Standard::Iso,
        "surface_texture_value",
    );
    assert_pair(
        "general roughness",
        &make_bundle([420.0, 297.0], vec![text_group("surface_texture", "Ra 1.6", json!({}))], Some(2)),
        &make_bundle(
            [420.0, 297.0],
            vec![text_group("surface_texture", "Ra 1.6", json!({})), text_group("note", "UNLESS OTHERWISE SPECIFIED Ra 3.2", json!({}))],
            Some(2),
        ),
        Standard::Iso,
        "surface_texture_general",
    );
    assert_pair(
        "plating note",
        &kind_sheet("note", "ZINC PLATED. Ra 1.6", json!({})),
        &kind_sheet("note", "ZINC PLATED. Ra 1.6 AFTER PLATING", json!({})),
        Standard::Iso,
        "surface_texture_plating",
    );

    // Coordinate axes (rule 57).
    assert_pair(
        "coordinate axes",
        &make_bundle(
            [420.0, 297.0],
            vec![json!({ "kind": "coordinate_system", "items": [{ "kind": "text", "text": "X" }, { "kind": "text", "text": "Y" }] })],
            Some(2),
        ),
        &make_bundle(
            [420.0, 297.0],
            vec![
                json!({ "kind": "coordinate_system", "items": [{ "kind": "text", "text": "X" }, { "kind": "text", "text": "Y" }, { "kind": "text", "text": "Z" }] }),
            ],
            Some(2),
        ),
        Standard::Iso,
        "coordinate_axes",
    );

    // Weld symbol (rule 100).
    assert_pair(
        "weld reference line",
        &make_bundle(
            [420.0, 297.0],
            vec![
                json!({ "kind": "weld", "items": [{ "kind": "stroke", "path": [{ "type": "line", "a": [0.0, 0.0], "b": [10.0, 5.0] }] }, { "kind": "text", "text": "GMAW" }] }),
            ],
            Some(2),
        ),
        &make_bundle(
            [420.0, 297.0],
            vec![
                json!({ "kind": "weld", "items": [{ "kind": "stroke", "path": [{ "type": "line", "a": [0.0, 0.0], "b": [10.0, 0.0] }] }, { "kind": "text", "text": "GMAW" }] }),
            ],
            Some(2),
        ),
        Standard::Iso,
        "weld_reference_line",
    );
}

#[test]
fn export_validation_and_report_formats() {
    let dir = std::env::temp_dir().join(format!("xtask-drawing-standards-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir temp");

    let good_pdf = dir.join("good.pdf");
    let bad_pdf = dir.join("bad.pdf");
    let good_svg = dir.join("good.svg");
    let bad_svg = dir.join("bad.svg");
    let good_dxf = dir.join("good.dxf");
    let bad_dxf = dir.join("bad.dxf");

    std::fs::write(&good_pdf, b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n%%EOF\n").unwrap();
    std::fs::write(&bad_pdf, b"not a pdf").unwrap();
    std::fs::write(&good_svg, r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 420 297"></svg>"#).unwrap();
    std::fs::write(&bad_svg, "<not-svg></not-svg>").unwrap();
    std::fs::write(&good_dxf, "0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n").unwrap();
    std::fs::write(&bad_dxf, "0\nEOF\n").unwrap();

    let clean = make_bundle([420.0, 297.0], vec![], Some(2));
    let good_report = check_bundle(&clean, Standard::Iso, &ExportFiles { pdf: Some(&good_pdf), svg: Some(&good_svg), dxf: Some(&good_dxf) });
    assert!(good_report.passed, "clean sheet + valid exports should pass: {:?}", good_report.findings);

    let bad_report = check_bundle(&clean, Standard::Iso, &ExportFiles { pdf: Some(&bad_pdf), svg: Some(&bad_svg), dxf: Some(&bad_dxf) });
    assert!(!bad_report.passed);
    assert!(has_rule(&bad_report.findings, "export_pdf"));
    assert!(has_rule(&bad_report.findings, "export_svg"));
    assert!(has_rule(&bad_report.findings, "export_dxf"));

    // Verify JSON and readable report outputs contain clause, object, and fix hint.
    let json_text = serde_json::to_string_pretty(&bad_report).expect("serialize report");
    assert!(json_text.contains("\"clause\""));
    assert!(json_text.contains("\"fix_hint\""));
    let readable = format_readable(&bad_report);
    assert!(readable.contains("FAIL (3 findings)"));
    assert!(readable.contains("fix:"));

    let _ = std::fs::remove_dir_all(&dir);
}
