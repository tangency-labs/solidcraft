use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::drawing::view::ViewPlace;
use solidcraft_doc::drawing_view::ViewSettings;

use super::{
    BaseParams, CopyParams, EditParams, InspectParams, MoveParams, PlaceParam, ProjectedParams, ScaleParam, SectionParams, SnapshotParams, ViewSet,
};
use crate::schema::input_schema_for;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};

#[test]
fn schemas_and_the_key_check_agree() {
    let keys = [
        "chord_mm",
        "decimals",
        "hide",
        "hide_bodies",
        "max_error_mm",
        "measure",
        "position_mm",
        "reference_hides_model",
        "reference_shown_percent",
        "reference_style",
        "scale",
        "scene",
        "sheet",
        "shows",
        "source",
        "tangent_edges",
        "units",
        "view",
        "visual_style",
    ];
    assert_keys(input_schema_for::<SnapshotParams>(), &keys);
    let base = [
        "configuration",
        "exploded",
        "follow_edge_lines",
        "hide",
        "hide_bodies",
        "overlays",
        "pose",
        "position_mm",
        "reference_hides_model",
        "reference_shown_percent",
        "reference_style",
        "scale",
        "sheet",
        "shows",
        "source",
        "tangent_edges",
        "thread_symbols",
        "view",
        "visual_style",
    ];
    assert_keys(input_schema_for::<BaseParams>(), &base);
    assert_keys(input_schema_for::<InspectParams>(), &["view"]);
    assert_keys(input_schema_for::<EditParams>(), &["set", "view"]);
    assert_keys(input_schema_for::<MoveParams>(), &["break_alignment", "position_mm", "sheet", "view"]);
    assert_keys(input_schema_for::<CopyParams>(), &["position_mm", "sheet", "view", "with_linked"]);
    assert_keys(input_schema_for::<ProjectedParams>(), &["axonometry", "parent", "place", "side"]);
}

#[test]
fn thin_hatching_is_an_optional_boolean_edit_of_the_view_itself() {
    let omitted = serde_json::from_value::<ViewSet>(json!({})).expect("empty edit");
    assert_eq!(omitted.hatch_thin_faces, None);
    for choice in [true, false] {
        let edit = serde_json::from_value::<ViewSet>(json!({"hatch_thin_faces": choice})).expect("boolean edit");
        assert_eq!(edit.hatch_thin_faces, Some(choice));
    }
    for invalid in [json!(null), json!(1), json!("true"), json!([]), json!({})] {
        assert!(serde_json::from_value::<ViewSet>(json!({"hatch_thin_faces": invalid})).is_err());
    }
}

/// `drawing.view.edit` changes what a saved view sets itself, field for field, and its direction,
/// place, link and cutting line, so the edit and the record keep one list of a view's settings.
/// The subtrees a view draws (`occurrences`) are its `source`, as `drawing.view.snapshot` takes them.
/// A section of its cut faces alone (#37702) is one optional choice of two names; without it the
/// section is read as before.
#[test]
fn a_section_reads_where_its_cut_faces_alone_go() {
    use solidcraft_doc::drawing::view::CutOnly;

    assert_keys(input_schema_for::<SectionParams>(), &["cut_only", "line", "line_mm", "parent", "place"]);
    let given = |extra: Value| {
        let mut p = json!({"parent": "v", "line": {"kind": "full", "points": [[0, 0], [0, 10]], "arrows": "left"}});
        if !extra.is_null() {
            p["cut_only"] = extra;
        }
        p
    };
    let schema = input_schema_for::<SectionParams>();
    for (named, only) in [(Value::Null, None), (json!("revolved"), Some(CutOnly::Revolved)), (json!("removed"), Some(CutOnly::Removed))] {
        let p = given(named);
        assert!(conforms(schema.as_value(), schema.as_value(), &p), "{p}");
        assert_eq!(serde_json::from_value::<SectionParams>(p).unwrap().cut_only.map(|only| only.0), only);
    }
    for bad in [json!("rotated"), json!(true), json!("")] {
        let p = given(bad);
        assert!(!conforms(schema.as_value(), schema.as_value(), &p), "{p}");
        assert!(serde_json::from_value::<SectionParams>(p.clone()).is_err(), "{p}");
    }
}

#[test]
fn the_edit_contract_lists_a_saved_views_settings() {
    let all = solidcraft_doc::drawing_view::ViewOverrides {
        scale: "1:2".parse().ok(),
        visual_style: Some(Default::default()),
        reference_style: Some(Default::default()),
        reference_hides_model: Some(false),
        tangent_edges: Some(Default::default()),
        occurrences: Some(Vec::new().into()),
        hide: Some(Vec::new().into()),
        hide_bodies: Some(Vec::new().into()),
        shows: Some(Default::default()),
        follow_edge_lines: Some(true),
        line_group: Some(Default::default()),
        exploded: Some(Default::default()),
        pose: Some(Default::default()),
        overlays: Some(Vec::new().into()),
        configuration: Some(Default::default()),
        thread_symbols: Some(true),
    };
    let own = serde_json::to_value(all).unwrap_or_default();
    let named = |key: &String| if key == "occurrences" { "source".to_string() } else { key.clone() };
    let mut theirs: Vec<String> = own.as_object().map(|o| o.keys().map(named).collect()).unwrap_or_default();
    // And the view's label, its turn and its axonometry (#13044), which aren't settings a child follows,
    // a section view's cut line, where it is lined up (#33230) and thin-face hatching, a detail view's region and border (#25423),
    // the view's own name (#24734), and the body whose flat a flat pattern view shows (#37216).
    theirs.extend(
        [
            "align",
            "axonometry",
            "body",
            "border",
            "boundary",
            "boundary_mm",
            "hatch_thin_faces",
            "label",
            "line",
            "line_align",
            "linked",
            "name",
            "place",
            "reference_shown_percent",
            "rotation",
            "view",
        ]
        .map(String::from),
    );
    theirs.sort();
    let schema = input_schema_for::<ViewSet>();
    let mut ours: Vec<String> = schema.as_value()["properties"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    ours.sort();
    assert_eq!(ours, theirs);
}

/// The contract takes the view's settings field for field, plus the sheet and the position, so
/// the snapshot and a saved view (W12) keep one parameter set.
#[test]
fn the_contract_lists_the_view_settings() {
    // With a scale: none is left out when written.
    let settings = serde_json::to_value(ViewSettings { scale: "1:2".parse().ok(), ..ViewSettings::default() }).unwrap_or_default();
    let mut theirs: Vec<String> = settings.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    // Beside a view's settings, the request's own: where it goes, its page, its lines' chord and
    // accuracy check, whether it wants the paper scene, what it draws (and whether it follows the design's eyes), and what it reads.
    theirs.extend(
        ["position_mm", "sheet", "chord_mm", "max_error_mm", "scene", "source", "hide", "hide_bodies", "shows", "measure", "units", "decimals"]
            .map(String::from),
    );
    theirs.sort();
    let schema = input_schema_for::<SnapshotParams>();
    let mut ours: Vec<String> = schema.as_value()["properties"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    ours.sort();
    assert_eq!(ours, theirs);
}

/// A place reads and writes as the record's own, and its hand-written schema says the same: what
/// the record writes fits exactly the branch named for its kind, and what the reader refuses fits
/// none. The match names every kind, so a new one stops this compiling until its branch is written.
#[test]
fn a_place_reads_and_writes_as_the_record_and_its_schema_says_so() {
    let schema = input_schema_for::<ProjectedParams>();
    let root = schema.as_value();
    let branches = root["$defs"]["PlaceParam"]["oneOf"].as_array().cloned().unwrap_or_default();
    let fitting = |v: &Value| branches.iter().filter(|b| conforms(root, b, v)).cloned().collect::<Vec<_>>();
    for place in [ViewPlace::At([12.5, -3.0]), ViewPlace::Aligned(42.0)] {
        let key = match place {
            ViewPlace::At(_) => "at",
            ViewPlace::Aligned(_) => "aligned",
        };
        let written = serde_json::to_value(PlaceParam(place)).unwrap();
        assert_eq!(written, serde_json::to_value(place).unwrap());
        assert_eq!(serde_json::from_value::<PlaceParam>(written.clone()).unwrap(), PlaceParam(place));
        let fits = fitting(&written);
        assert_eq!(fits.len(), 1, "{written}");
        assert_eq!(fits[0]["required"], json!([key]), "{written}");
    }
    let refused = [
        json!(5),
        json!("at"),
        json!({}),
        json!({"at": [1]}),
        json!({"at": [1, 2, 3]}),
        json!({"at": ["a", 0]}),
        json!({"aligned": "x"}),
        json!({"aligned": null}),
        json!({"at": [1, 2], "aligned": 3}),
        json!({"AT": [1, 2]}),
        json!({"beside": 1}),
    ];
    for bad in refused {
        assert!(serde_json::from_value::<PlaceParam>(bad.clone()).is_err(), "{bad}");
        assert_eq!(fitting(&bad), Vec::<Value>::new(), "{bad}");
    }
}

/// A scale's text pattern allows what `Scale` reads: the whitespace `trim` removes, round each
/// number. `conforms` doesn't read patterns, so the pattern's text is pinned here, next to the
/// reader's answer.
#[test]
fn the_scale_pattern_allows_what_the_parser_trims() {
    let read = |text: &str| serde_json::from_value::<ScaleParam>(json!(text)).ok();
    assert_eq!(read(" 1 :\t2\u{a0}"), read("1:2"));
    let ws = crate::schema::types::whitespace_class();
    let pattern = format!("^[{ws}]*[0-9]+(\\.[0-9]+)?[{ws}]*:[{ws}]*[0-9]+(\\.[0-9]+)?[{ws}]*$");
    assert_eq!(schemars::schema_for!(ScaleParam).as_value()["pattern"], json!(pattern));
}

#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("drawing.view.snapshot", json!({"scale": "0:1"})),
        ("drawing.view.snapshot", json!({"view": "Front"})),
        ("drawing.view.snapshot", json!({"visual_style": "shaded_visible"})),
        ("drawing.view.snapshot", json!({"sheet": {"dpi": 1e9}})),
    ]);
}

#[test]
fn exact_sheet_segments_do_not_broaden_projected_view_paths() {
    use crate::schema::drawing_scene::SheetPathSegResult;
    use crate::schema::output_schema_for;
    use cad_values::{MAX_BEZIER_CTRL, Seg2, Vec2};
    let projected = output_schema_for::<super::PathSegResult>();
    let sheet = output_schema_for::<SheetPathSegResult>();
    let accepts = |schema: &schemars::Schema, value: &Value| conforms(schema.as_value(), schema.as_value(), value);
    for segment in [Seg2::Line { a: Vec2::ZERO, b: Vec2::X }, Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: 0.0, sweep: 1.0 }] {
        let value = serde_json::to_value(segment).unwrap();
        assert!(accepts(&projected, &value) && accepts(&sheet, &value), "{value}");
    }
    let mut controls = [Vec2::ZERO; MAX_BEZIER_CTRL];
    for (i, point) in controls.iter_mut().take(6).enumerate() {
        *point = Vec2::new(i as f64, (i % 2) as f64);
    }
    for segment in [
        Seg2::Cubic { p0: Vec2::ZERO, p1: Vec2::Y, p2: Vec2::new(1.0, 1.0), p3: Vec2::X },
        Seg2::Conic { a: Vec2::ZERO, apex: Vec2::Y, b: Vec2::X, w: 2.0 / 3.0 },
        Seg2::Bezier { n: 5, p: controls },
    ] {
        let value = serde_json::to_value(segment).unwrap();
        assert!(accepts(&sheet, &value), "{value}");
        assert!(!accepts(&projected, &value), "projected-view line/arc contract broadened: {value}");
        let mut extra = value.clone();
        extra["unexpected"] = json!(true);
        assert!(!accepts(&sheet, &extra), "{extra}");
    }
    let mut bezier = serde_json::to_value(Seg2::Bezier { n: 5, p: controls }).unwrap();
    for degree in [3, 10] {
        bezier["n"] = json!(degree);
        assert!(!accepts(&sheet, &bezier), "{bezier}");
    }
    bezier["n"] = json!(5);
    bezier["p"].as_array_mut().unwrap().pop();
    assert!(!accepts(&sheet, &bezier), "all serialized control slots are required: {bezier}");
    assert!(!accepts(&sheet, &json!({"type": "cubic", "p0": [0,0], "p1": [0,1], "p2": [1,1]})));
    assert!(!accepts(&sheet, &json!({"type": "conic", "a": [0,0], "apex": [0,1], "b": [1,0], "w": 0})));
}

/// The same strict alignment input is accepted on create and edit; no arbitrary-edge reference
/// or persistent rule can accidentally deserialize as this resolve-once request.
#[test]
fn flat_alignment_contracts_accept_only_the_current_selection_forms() {
    use super::{FlatAlignment, FlatParams};
    let schema = input_schema_for::<FlatAlignment>();
    for value in [json!("longest_edge"), json!({"bend":1,"to":"horizontal"}), json!({"bend":2,"to":"vertical"})] {
        assert!(conforms(schema.as_value(), schema.as_value(), &value), "{value}");
        assert!(serde_json::from_value::<FlatParams>(json!({"sheet":"Sheet 1","align":value})).is_ok());
        assert!(serde_json::from_value::<ViewSet>(json!({"align":value})).is_ok());
    }
    for value in [
        Value::Null,
        json!("blank_axes"),
        json!({}),
        json!({"bend":-1,"to":"horizontal"}),
        json!({"bend":1.5,"to":"horizontal"}),
        json!({"bend":1}),
        json!({"bend":1,"to":"diagonal"}),
        json!({"bend":1,"to":"horizontal","persistent":true}),
        json!({"edge":1,"to":"horizontal"}),
    ] {
        assert!(serde_json::from_value::<FlatParams>(json!({"sheet":"Sheet 1","align":value})).is_err(), "{value}");
        assert!(serde_json::from_value::<ViewSet>(json!({"align":value})).is_err(), "{value}");
        assert!(!conforms(schema.as_value(), schema.as_value(), &value), "{value}");
    }
}
