use solidcraft_derive::json;

#[test]
fn a_saved_break_can_be_inspected_cleared_and_undone() {
    let mut s = crate::Session::default();
    s.execute("solid.box", &json!({"length":200,"width":20,"height":10,"body_name":"Rail"})).unwrap();
    s.execute("drawing.create", &json!({})).unwrap();
    let base = s.execute("drawing.view.base", &json!({"sheet":"Sheet 1","view":"front","scale":"1:2"})).unwrap();
    let angle = -std::f64::consts::FRAC_PI_2;
    let view = &base["view"];
    let inspect = json!({"view":view});
    let dimension = s
        .execute(
            "drawing.dimension.add",
            &json!({
                "view":view,"kind":{"linear":{"a":[0,0,0],"b":[200,0,0],"direction":"horizontal"}}
            }),
        )
        .unwrap();
    let set = json!({"view":view,"angle_rad":angle,"breaks":[{"start":60.0,"end":140.0,"gap_mm":5.0}]});
    let before = s.drawing("test").unwrap().clone();
    let export = json!({"sheet":"Sheet 1","format":"svg"});
    let original_svg = s.execute("drawing.export", &export).unwrap()["svg"].as_str().unwrap().to_owned();
    let steps = s.undo.len();
    let result = s.execute(super::SAVE, &set).unwrap();
    assert_eq!(result["shortening_mm"], 35.0);
    assert_eq!(s.undo.len(), steps + 1);
    let saved = s.drawing("test").unwrap().clone();
    let read = s.execute("drawing.view.inspect", &inspect).unwrap();
    assert_eq!(read["breaks"]["breaks"], set["breaks"]);
    assert_eq!(read["breaks"]["shortening_axis"], json!([1.0, 0.0]));
    let measured = s.execute("drawing.dimension.inspect", &json!({"dimension":dimension["dimension"]})).unwrap();
    assert_eq!(measured["value"], 200.0);
    assert_eq!(measured["text"], "200.00");
    let arrows = measured["layout"]["arrows"].as_array().unwrap();
    assert_eq!(arrows.len(), 2);
    let width = (arrows[0]["tip"][0].as_f64().unwrap() - arrows[1]["tip"][0].as_f64().unwrap()).abs();
    assert!((width - 65.0).abs() < 1e-8, "200 mm at 1:2 less 35 mm of shortening: {measured}");
    let shortened_svg = s.execute("drawing.export", &export).unwrap()["svg"].as_str().unwrap().to_owned();
    assert_ne!(original_svg, shortened_svg);
    s.execute(super::SAVE, &set).unwrap();
    assert_eq!(s.undo.len(), steps + 1, "reapplying unchanged breaks keeps the undo history");
    let invalid = json!({"view":view,"angle_rad":angle,"breaks":[{"start":60,"end":60,"gap_mm":5}]});
    assert!(s.execute(super::SAVE, &invalid).is_err());
    let oversized = json!({"view":view,"angle_rad":angle,"breaks": vec![json!({"start":60,"end":140,"gap_mm":5});65]});
    for mode in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Warn, crate::schema::ParamCheck::Strict] {
        s.param_check = mode;
        assert!(s.execute(super::SAVE, &oversized).is_err());
    }
    assert_eq!(s.undo.len(), steps + 1);
    assert_eq!(s.drawing("test").unwrap(), &saved);
    s.execute(super::SAVE, &json!({"view":view,"angle_rad":angle,"breaks":[]})).unwrap();
    assert_eq!(s.drawing("test").unwrap(), &before);
    assert_eq!(s.execute("drawing.export", &export).unwrap()["svg"], original_svg);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.drawing("test").unwrap(), &saved);
    assert_eq!(s.execute("drawing.export", &export).unwrap()["svg"], shortened_svg);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.drawing("test").unwrap(), &before);
}

#[test]
fn break_preview_is_read_only_and_reports_empty_gap_picks() {
    let mut s = crate::Session::new(Default::default());
    let before = serde_json::to_value(&s.doc).unwrap();
    let r = s
        .execute(
            "drawing.break.preview",
            &json!({
                "angle_rad": -std::f64::consts::FRAC_PI_2, "scale": "1:2",
                "breaks": [{"start":60,"end":140,"gap_mm":5}],
                "lines": [[[0,0],[200,0]]], "paper_points": [[32,0],[65,0]]
            }),
        )
        .unwrap();
    assert_eq!(r["lines"].as_array().unwrap().len(), 2);
    assert_eq!(r["shortening_mm"], 35.0);
    assert!(r["model_points"][0].is_null());
    assert!((r["model_points"][1][0].as_f64().unwrap() - 200.0).abs() < 1e-9);
    assert_eq!(serde_json::to_value(&s.doc).unwrap(), before);
    assert!(super::COMMANDS[0].contract.is_some());
    assert!(super::COMMANDS[0].output.is_some());
    assert!(!super::COMMANDS[0].undoable);
}

#[test]
fn bad_previews_refuse_atomically_including_record_and_output_caps() {
    let mut s = crate::Session::new(Default::default());
    let before = serde_json::to_value(&s.doc).unwrap();
    let cases = [
        json!({"angle_rad":0,"scale":"1:1","breaks":[{"start":0,"end":0,"gap_mm":1}]}),
        json!({"angle_rad":0,"scale":"1:0"}),
        json!({"angle_rad":0,"scale":"1:1","extra":true}),
        json!({"angle_rad":0,"scale":"1:1","lines":vec![[[0,0],[1,1]];2001]}),
        json!({"angle_rad":0,"scale":"1:1","breaks":vec![json!({"start":0,"end":10,"gap_mm":1});65]}),
    ];
    for mode in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Warn, crate::schema::ParamCheck::Strict] {
        s.param_check = mode;
        for p in &cases {
            assert!(s.execute("drawing.break.preview", p).is_err());
        }
    }
    let bands: Vec<_> = (0..64).map(|i| json!({"start":i*20+5,"end":i*20+15,"gap_mm":1})).collect();
    assert!(
        s.execute(
            "drawing.break.preview",
            &json!({"angle_rad":0,"shortening_axis":[0,1],"scale":"1:1","breaks":bands,"lines":vec![[[0,0],[0,1300]];400]})
        )
        .is_err()
    );
    assert_eq!(serde_json::to_value(&s.doc).unwrap(), before);
}

#[test]
fn oblique_preview_defaults_to_horizontal_alignment_and_accepts_vertical_axis() {
    let mut s = crate::Session::new(Default::default());
    let r = s
        .execute(
            "drawing.break.preview",
            &json!({"angle_rad":-42_f64.to_radians(),"scale":"1:1",
        "breaks":[{"start":75,"end":130,"gap_mm":8}], "lines":[[[0,0],[240,0]],[[0,70],[240,70]]]}),
        )
        .unwrap();
    assert_eq!(r["shortening_axis"], json!([1.0, 0.0]));
    for line in r["lines"].as_array().unwrap() {
        assert_eq!(line[0][1], line[1][1]);
        assert!([0.0, 70.0].contains(&line[0][1].as_f64().unwrap()));
    }
    let r = s
        .execute(
            "drawing.break.preview",
            &json!({"angle_rad":0,"shortening_axis":[0,1],"scale":"1:1",
        "breaks":[{"start":30,"end":60,"gap_mm":5}],"lines":[[[10,0],[10,100]]]}),
        )
        .unwrap();
    assert_eq!(r["lines"][1], json!([[10.0, 35.0], [10.0, 75.0]]));
}

/// Both editing orders refuse the unsupported combination before changing the drawing or undo.
/// Clearing the overlay makes the same break valid again; ordinary overlay behavior is unchanged.
#[test]
fn overlays_and_breaks_are_refused_atomically_in_both_editing_orders() {
    let mut s = crate::Session::default();
    s.execute("solid.box", &json!({"length":200,"width":20,"height":10})).unwrap();
    s.execute("drawing.create", &json!({})).unwrap();
    let made = s.execute("drawing.view.base", &json!({"sheet":"Sheet 1","view":"front","scale":"1:2"})).unwrap();
    let view = &made["view"];
    let bands = json!({"view":view,"angle_rad":-std::f64::consts::FRAC_PI_2,"breaks":[{"start":60,"end":140,"gap_mm":5}]});
    let edit = json!({"view":view,"set":{"overlays":["designed"]}});
    s.execute("drawing.view.break", &bands).unwrap();
    let (before, undo, revision) = (s.drawing("test").unwrap().clone(), s.undo.len(), s.revision);
    let why = s.execute("drawing.view.edit", &edit).unwrap_err().to_string();
    assert!(why.contains("overlays on a broken view"), "{why}");
    assert_eq!(s.drawing("test").unwrap(), &before);
    assert_eq!((s.undo.len(), s.revision), (undo, revision));
    s.execute("drawing.view.break", &json!({"view":view,"angle_rad":-std::f64::consts::FRAC_PI_2,"breaks":[]})).unwrap();
    s.execute("drawing.view.edit", &edit).unwrap();
    let (before, undo, revision) = (s.drawing("test").unwrap().clone(), s.undo.len(), s.revision);
    let why = s.execute("drawing.view.break", &bands).unwrap_err().to_string();
    assert!(why.contains("overlays on a broken view"), "{why}");
    assert_eq!(s.drawing("test").unwrap(), &before);
    assert_eq!((s.undo.len(), s.revision), (undo, revision));
    s.execute("drawing.view.edit", &json!({"view":view,"set":{"overlays":[]}})).unwrap();
    s.execute("drawing.view.break", &bands).unwrap();
    let id = solidcraft_doc::ids::decode(view.as_str().unwrap()).unwrap();
    let mut candidate = (**s.drawing("test").unwrap()).clone();
    std::sync::Arc::make_mut(candidate.views.iter_mut().find(|v| v.id == id).unwrap()).settings.overlays =
        Some(std::sync::Arc::from([solidcraft_doc::drawing_view::Pose::Designed]));
    let why = crate::drawing_scene::validate_broken_view(&s, &candidate, id).unwrap_err().to_string();
    assert!(why.contains("overlays on a broken view"), "{why}");
}

/// A real 70 mm ledge on a fused 200 mm rail: both cut lines cross one ordinary profile.
fn stepped_break_rail() -> (crate::Session, serde_json::Value) {
    let mut s = crate::Session::default();
    s.execute("solid.box", &json!({"length":70,"width":20,"height":10,"body_name":"Short"})).unwrap();
    s.execute("solid.box", &json!({"length":130,"width":20,"height":6,"corner":[70,0,0],"operation":"join","targets":["Short"]})).unwrap();
    s.execute("drawing.create", &json!({})).unwrap();
    let view = s.execute("drawing.view.base", &json!({"sheet":"Sheet 1","view":"front","scale":"1:2"})).unwrap()["view"].clone();
    (s, view)
}

fn ledge_dimension(view: &serde_json::Value) -> serde_json::Value {
    json!({"view":view,"kind":{"linear":{"a":[0,0,10],"b":[70,0,10],"direction":"horizontal"}}})
}

fn cut_ledge(view: &serde_json::Value) -> serde_json::Value {
    json!({"view":view,"angle_rad":-std::f64::consts::FRAC_PI_2,"breaks":[{"start":40,"end":80,"gap_mm":5}]})
}

#[test]
fn saving_a_break_refuses_to_remove_an_existing_dimension_anchor() {
    let (mut s, view) = stepped_break_rail();
    let dimension = s.execute("drawing.dimension.add", &ledge_dimension(&view)).unwrap()["dimension"].clone();
    let inspect = json!({"dimension":dimension});
    let measured = s.execute("drawing.dimension.inspect", &inspect).unwrap();
    assert_eq!(measured["text"], "70.00");
    assert!(measured["layout"].is_object(), "{measured}");
    let (before, undo, revision) = (s.drawing("test").unwrap().clone(), s.undo.len(), s.revision);
    let why = s.execute(super::SAVE, &cut_ledge(&view)).unwrap_err().to_string();
    assert!(why.contains("anchor inside a removed break span"), "{why}");
    assert_eq!(s.drawing("test").unwrap(), &before);
    assert_eq!((s.undo.len(), s.revision), (undo, revision));
    assert_eq!(s.execute("drawing.dimension.inspect", &inspect).unwrap()["layout"], measured["layout"]);
    // Cutting beyond the ledge retains both anchors, so the same dimension keeps its layout.
    s.execute(super::SAVE, &json!({"view":view,"angle_rad":-std::f64::consts::FRAC_PI_2,"breaks":[{"start":85,"end":140,"gap_mm":5}]})).unwrap();
    let measured = s.execute("drawing.dimension.inspect", &inspect).unwrap();
    assert_eq!(measured["text"], "70.00");
    assert!(measured["layout"].is_object(), "{measured}");
}

#[test]
fn dimensions_added_or_edited_on_broken_views_keep_their_anchors() {
    let (mut s, view) = stepped_break_rail();
    s.execute(super::SAVE, &cut_ledge(&view)).unwrap();
    let (before, undo, revision) = (s.drawing("test").unwrap().clone(), s.undo.len(), s.revision);
    for dry_run in [false, true] {
        let mut add = ledge_dimension(&view);
        add["dry_run"] = json!(dry_run);
        let why = s.execute("drawing.dimension.add", &add).unwrap_err().to_string();
        assert!(why.contains("anchor inside a removed break span"), "{why}");
        assert_eq!(s.drawing("test").unwrap(), &before);
        assert_eq!((s.undo.len(), s.revision), (undo, revision));
    }
    let dimension = s
        .execute("drawing.dimension.add", &json!({"view":view,"kind":{"linear":{"a":[0,0,0],"b":[200,0,0],"direction":"horizontal"}}}))
        .unwrap()["dimension"]
        .clone();
    s.execute("drawing.dimension.edit", &json!({"dimension":dimension,"set":{"decimals":1,"offset_mm":-12}})).unwrap();
    let measured = s.execute("drawing.dimension.inspect", &json!({"dimension":dimension})).unwrap();
    assert_eq!(measured["value"], 200.0);
    assert_eq!(measured["text"], "200.0");
    assert!(measured["layout"].is_object(), "{measured}");
}

/// Older versions could save this combination. Editing it must explain the missing anchor,
/// rather than report success for a dimension that remains absent from the drawing.
#[test]
fn editing_a_legacy_hidden_dimension_refuses_atomically() {
    let (mut s, view) = stepped_break_rail();
    let dimension = s.execute("drawing.dimension.add", &ledge_dimension(&view)).unwrap()["dimension"].clone();
    let view = solidcraft_doc::ids::decode(view.as_str().unwrap()).unwrap();
    s.edit_drawing("test", |drawing| {
        let record = drawing.views.iter_mut().find(|record| record.id == view).unwrap();
        std::sync::Arc::make_mut(record).breaks = Some(solidcraft_doc::drawing::view::ViewBreaks {
            line_angle: -std::f64::consts::FRAC_PI_2,
            shortening_axis: [1.0, 0.0],
            bands: vec![solidcraft_geom::drawing_break::Band { start: 40.0, end: 80.0, gap_mm: 5.0 }],
        });
        Ok(())
    })
    .unwrap();
    let (before, undo, revision) = (s.drawing("test").unwrap().clone(), s.undo.len(), s.revision);
    let why = s.execute("drawing.dimension.edit", &json!({"dimension":dimension,"set":{"decimals":1}})).unwrap_err().to_string();
    assert!(why.contains("anchor inside a removed break span"), "{why}");
    assert_eq!(s.drawing("test").unwrap(), &before);
    assert_eq!((s.undo.len(), s.revision), (undo, revision));
}
