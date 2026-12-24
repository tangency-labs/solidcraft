use cad_values::Vec2;
use solidcraft_derive::json;
use solidcraft_geom::Seg2Geom;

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

/// A view takes a sketch or breaks, not both, whichever comes first: a sketch isn't moved with the parts a
/// break brings together. Each refusal says what to do and changes nothing. A drawing file that has both
/// keeps them: its sketch opens and its breaks can be changed and taken away.
#[test]
fn a_view_takes_a_sketch_or_breaks_but_not_both() {
    let mut s = crate::Session::default();
    s.execute("solid.box", &json!({"length":200,"width":20,"height":10})).unwrap();
    s.execute("drawing.create", &json!({})).unwrap();
    let view = s.execute("drawing.view.base", &json!({"sheet":"Sheet 1","view":"front","scale":"1:2"})).unwrap()["view"].clone();
    let angle = -std::f64::consts::FRAC_PI_2;
    let bands = json!({"view":view,"angle_rad":angle,"breaks":[{"start":60,"end":140,"gap_mm":5}]});
    let none = json!({"view":view,"angle_rad":angle,"breaks":[]});
    let refused = |s: &mut crate::Session, command: &str, params: &serde_json::Value, why: &str| {
        let (before, undo) = (s.doc.clone(), s.undo.len());
        let error = s.execute(command, params).unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
        assert!(std::sync::Arc::ptr_eq(&s.doc, &before) && s.undo.len() == undo);
    };
    s.execute(super::SAVE, &bands).unwrap();
    let id = solidcraft_doc::ids::decode(view.as_str().unwrap()).unwrap();
    let saved_breaks = s.drawing("test").unwrap().views.iter().find(|v| v.id == id).unwrap().breaks.clone();
    refused(&mut s, "drawing.sketch.create", &json!({"owner":view}), "remove the view's breaks first");
    s.execute(super::SAVE, &none).unwrap();
    let sketch = s.execute("drawing.sketch.create", &json!({"owner":view})).unwrap()["sketch"].clone();
    s.execute("sketch.line", &json!({"points":[[0,0],[40,0]]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    refused(&mut s, super::SAVE, &bands, "delete the view's sketch first");

    let mut both = (**s.drawing("test").unwrap()).clone();
    std::sync::Arc::make_mut(both.views.iter_mut().find(|v| v.id == id).unwrap()).breaks = saved_breaks;
    s.doc_mut().put_drawing(std::sync::Arc::new(both));
    s.execute("drawing.sketch.edit", &json!({"sketch":sketch})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute(super::SAVE, &json!({"view":view,"angle_rad":angle,"breaks":[{"start":70,"end":140,"gap_mm":5}]})).unwrap();
    s.execute(super::SAVE, &none).unwrap();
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

/// A 200 mm by 50 mm rail with a 40 mm mitre at its right-hand top edge, seen from the front at 1:2:
/// the mitre runs from (160, 0, 50) to (200, 0, 10), the long top edge from x = 0 to 160.
fn mitred_rail() -> (crate::Session, serde_json::Value) {
    let mut s = crate::Session::default();
    s.execute("solid.box", &json!({"length":200,"width":20,"height":50,"body_name":"Rail"})).unwrap();
    s.execute("solid.chamfer", &json!({"edges":[[200,10,50]],"distance":40,"body":"Rail"})).unwrap();
    s.execute("drawing.create", &json!({})).unwrap();
    let view = s.execute("drawing.view.base", &json!({"sheet":"Sheet 1","view":"front","scale":"1:2"})).unwrap()["view"].clone();
    (s, view)
}

/// The angle between the mitre and the long top edge, or with `other_side` its supplement.
fn mitre_angle(view: &serde_json::Value, other_side: bool) -> serde_json::Value {
    json!({"view":view,"kind":{"angle":{"a":[180,0,30],"b":[80,0,50],"other_side":other_side}}})
}

/// An angle and a break on one view (#34337): the break across the straight middle leaves the
/// mitre whole and slides the long top edge along itself, so both stay on the view in their own
/// directions. The angle is kept when the break comes after it, can be added after the break,
/// reads as modelled, is drawn, and saves and reads back.
#[test]
fn an_angle_dimension_and_a_break_clear_of_its_edges_share_a_view_in_either_order() {
    let (mut s, view) = mitred_rail();
    let first = s.execute("drawing.dimension.add", &mitre_angle(&view, false)).unwrap()["dimension"].clone();
    s.execute(super::SAVE, &cut_middle(&view, 60.0, 140.0)).unwrap();
    let measured = s.execute("drawing.dimension.inspect", &json!({"dimension":first})).unwrap();
    assert_eq!(measured["text"], "45.00°", "{measured}");
    assert!((measured["value"].as_f64().unwrap() - 45.0).abs() < 1e-9, "{measured}");
    assert!(measured["layout"].is_object(), "the angle is drawn on the broken view: {measured}");
    let second = s.execute("drawing.dimension.add", &mitre_angle(&view, true)).unwrap()["dimension"].clone();
    let measured = s.execute("drawing.dimension.inspect", &json!({"dimension":second})).unwrap();
    assert_eq!(measured["text"], "135.00°", "{measured}");
    assert!(measured["layout"].is_object(), "{measured}");
    let saved = (**s.drawing("test").unwrap()).clone();
    assert_eq!(saved.dimensions.len(), 2);
    assert_eq!(solidcraft_doc::drawing::Drawing::from_json(&saved.to_json().unwrap()).unwrap(), saved);
}

/// A break across the mitre itself would draw it turned, so the angle can't be shown: refused in
/// either order, naming why, with the drawing and the undo history as they were.
#[test]
fn an_angle_dimension_is_refused_with_a_break_across_its_edge_at_a_slant() {
    let (mut s, view) = mitred_rail();
    s.execute("drawing.dimension.add", &mitre_angle(&view, false)).unwrap();
    let (before, undo, revision) = (s.drawing("test").unwrap().clone(), s.undo.len(), s.revision);
    let why = s.execute(super::SAVE, &cut_middle(&view, 170.0, 190.0)).unwrap_err().to_string();
    assert!(why.contains("crosses a break at a slant"), "{why}");
    assert_eq!(s.drawing("test").unwrap(), &before);
    assert_eq!((s.undo.len(), s.revision), (undo, revision));

    let (mut s, view) = mitred_rail();
    s.execute(super::SAVE, &cut_middle(&view, 170.0, 190.0)).unwrap();
    let (before, undo, revision) = (s.drawing("test").unwrap().clone(), s.undo.len(), s.revision);
    let why = s.execute("drawing.dimension.add", &mitre_angle(&view, false)).unwrap_err().to_string();
    assert!(why.contains("crosses a break at a slant"), "{why}");
    assert_eq!(s.drawing("test").unwrap(), &before);
    assert_eq!((s.undo.len(), s.revision), (undo, revision));
}

/// A shaft along X from x = 0 to 900, seen from the front at 1:5 with the given visual style, and
/// `parts` more cylinders joined or cut on it as [diameter, from x, to x, operation].
fn round_shaft(diameter: f64, parts: &[(f64, f64, f64, &str)], style: &str) -> (crate::Session, serde_json::Value) {
    let mut s = crate::Session::default();
    s.execute("solid.cylinder", &json!({"diameter":diameter,"height":900,"axis":"X","body_name":"Shaft"})).unwrap();
    for &(diameter, from, to, operation) in parts {
        let part = json!({"diameter":diameter,"height":to - from,"base":[from,0,0],"axis":"X","operation":operation,"targets":["Shaft"]});
        s.execute("solid.cylinder", &part).unwrap();
    }
    s.execute("drawing.create", &json!({})).unwrap();
    let view = s.execute("drawing.view.base", &json!({"sheet":"Sheet 1","view":"front","scale":"1:5","visual_style":style})).unwrap()["view"].clone();
    (s, view)
}

/// One vertical band from x = 300 to 600 with a 5 mm paper gap: 60 mm of paper less the gap.
fn cut_middle(view: &serde_json::Value, start: f64, end: f64) -> serde_json::Value {
    json!({"view":view,"angle_rad":-std::f64::consts::FRAC_PI_2,"breaks":[{"start":start,"end":end,"gap_mm":5}]})
}

/// What a broken view draws on its sheet: its zigzag break marks (as their two ends), its solid
/// strokes and its dashed ones, each as its segments' ends.
struct Drawn {
    marks: Vec<[Vec2; 2]>,
    solid: Vec<[Vec2; 2]>,
    dashed: Vec<[Vec2; 2]>,
    width_mm: f64,
}

fn drawn(s: &crate::Session, view: &serde_json::Value) -> Drawn {
    use solidcraft_geom::paper::{Item, ObjectKind};
    let id = solidcraft_doc::ids::decode(view.as_str().unwrap()).unwrap();
    let d = s.drawing("test").unwrap().clone();
    let sheet = d.view(id).unwrap().sheet;
    let built = crate::drawing_scene::build(s, &d, sheet).unwrap();
    let state = built.views.iter().find(|state| state.view == id).unwrap();
    assert_eq!(state.status, crate::drawing_scene::Status::Drawn, "{:?}", state.status);
    let group = built.scene.groups.iter().find(|group| group.kind == ObjectKind::View && group.object == id).unwrap();
    let (mut marks, mut solid, mut dashed) = (Vec::new(), Vec::new(), Vec::new());
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for item in &group.items {
        let Item::Stroke { path, pattern, .. } = item else { continue };
        let ends: Vec<[Vec2; 2]> = path.iter().map(|seg| [seg.start(), seg.end()]).collect();
        for &[a, b] in &ends {
            (low, high) = (low.min(a.x).min(b.x), high.max(a.x).max(b.x));
        }
        match (path.len(), pattern) {
            // A zigzag is the only stroke of twelve segments.
            (12, None) => marks.push([path[0].start(), path[11].end()]),
            (_, None) => solid.extend(ends),
            (_, Some(_)) => dashed.extend(ends),
        }
    }
    Drawn { marks, solid, dashed, width_mm: high - low }
}

/// The horizontal strokes at height `y` on paper, relative to the view's top silhouette `top`.
fn horizontal_at(lines: &[[Vec2; 2]], y: f64) -> Vec<[Vec2; 2]> {
    lines.iter().copied().filter(|[a, b]| (a.y - y).abs() < 1e-6 && (b.y - y).abs() < 1e-6 && (a.x - b.x).abs() > 1e-6).collect()
}

/// The height of the zigzags, which run square to the shaft across its outline.
fn mark_heights(drawn: &Drawn) -> Vec<f64> {
    drawn.marks.iter().map(|[a, b]| ((a.y - b.y).abs() * 1e6).round() / 1e6).collect()
}

/// A 900 mm by 30 mm shaft (#29148): the cut lines cross its two silhouettes, each silhouette is
/// cut in two, the ends close up by the 55 mm removed, and its length between the end faces and
/// its diameter between its silhouettes keep their model measurements.
#[test]
fn a_round_shaft_breaks_across_its_silhouettes() {
    let (mut s, view) = round_shaft(30.0, &[], "visible");
    let length = s
        .execute("drawing.dimension.add", &json!({"view":view,"kind":{"faces":{"a":[0,0,0],"b":[900,0,0],"direction":"horizontal"}}}))
        .unwrap()["dimension"]
        .clone();
    let across =
        s.execute("drawing.dimension.add", &json!({"view":view,"kind":{"cylinder":{"face":[450,0,15]}},"offset_mm":10})).unwrap()["dimension"]
            .clone();
    let whole = drawn(&s, &view);
    assert!((whole.width_mm - 180.0).abs() < 1e-6, "{}", whole.width_mm);
    let result = s.execute(super::SAVE, &cut_middle(&view, 300.0, 600.0)).unwrap();
    assert_eq!(result["shortening_mm"], 55.0);
    let broken = drawn(&s, &view);
    assert!((broken.width_mm - 125.0).abs() < 1e-6, "{}", broken.width_mm);
    assert_eq!(mark_heights(&broken), [6.0, 6.0], "both cut lines span the 30 mm diameter at 1:5");
    let top = broken.solid.iter().flatten().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
    for y in [top, top - 6.0] {
        let pieces = horizontal_at(&broken.solid, y);
        assert_eq!(pieces.len(), 2, "each silhouette is cut in two: {pieces:?}");
        let span: f64 = pieces.iter().map(|[a, b]| (a.x - b.x).abs()).sum();
        assert!((span - 120.0).abs() < 1e-6, "600 mm of silhouette is left at 1:5: {span}");
    }
    let measured = s.execute("drawing.dimension.inspect", &json!({"dimension":length})).unwrap();
    // Measured between the end faces, to roundoff.
    assert!((measured["value"].as_f64().unwrap() - 900.0).abs() < 1e-9, "{measured}");
    assert_eq!(measured["text"], "900.00");
    let arrows = measured["layout"]["arrows"].as_array().unwrap();
    let width = (arrows[0]["tip"][0].as_f64().unwrap() - arrows[1]["tip"][0].as_f64().unwrap()).abs();
    assert!((width - 125.0).abs() < 1e-6, "900 mm at 1:5 less 55 mm of shortening: {measured}");
    let diameter = s.execute("drawing.dimension.inspect", &json!({"dimension":across})).unwrap();
    assert!((diameter["value"].as_f64().unwrap() - 30.0).abs() < 1e-9, "{diameter}");
}

/// A tube's bore, drawn hidden, is cut at the same lines as its outside; the break marks span the
/// outside only.
#[test]
fn a_tube_breaks_its_hidden_bore_with_its_outline() {
    let (mut s, view) = round_shaft(30.0, &[(20.0, 0.0, 900.0, "cut")], "visible_hidden");
    s.execute(super::SAVE, &cut_middle(&view, 300.0, 600.0)).unwrap();
    let broken = drawn(&s, &view);
    assert!((broken.width_mm - 125.0).abs() < 1e-6, "{}", broken.width_mm);
    assert_eq!(mark_heights(&broken), [6.0, 6.0]);
    let top = broken.solid.iter().flatten().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
    for y in [top - 1.0, top - 5.0] {
        let pieces = horizontal_at(&broken.dashed, y);
        assert_eq!(pieces.len(), 2, "each hidden bore line is cut in two at y {y}: {:?}", broken.dashed);
        let span: f64 = pieces.iter().map(|[a, b]| (a.x - b.x).abs()).sum();
        assert!((span - 120.0).abs() < 1e-6, "600 mm of bore is left at 1:5: {span}");
    }
}

/// A shaft stepped from 30 mm to 20 mm at x = 300, cut in its thin part: the marks span the thin
/// part only and both lengths read as modelled.
#[test]
fn a_stepped_shaft_breaks_in_its_thin_part() {
    let (mut s, view) = round_shaft(20.0, &[(30.0, 0.0, 300.0, "join")], "visible");
    let overall = s
        .execute("drawing.dimension.add", &json!({"view":view,"kind":{"faces":{"a":[0,0,0],"b":[900,0,0],"direction":"horizontal"}}}))
        .unwrap()["dimension"]
        .clone();
    let thin = s
        .execute(
            "drawing.dimension.add",
            &json!({"view":view,"kind":{"faces":{"a":[300,0,12],"b":[900,0,0],"direction":"horizontal"}},"offset_mm":-10}),
        )
        .unwrap()["dimension"]
        .clone();
    s.execute(super::SAVE, &cut_middle(&view, 450.0, 750.0)).unwrap();
    let broken = drawn(&s, &view);
    assert!((broken.width_mm - 125.0).abs() < 1e-6, "{}", broken.width_mm);
    assert_eq!(mark_heights(&broken), [4.0, 4.0], "the cut lines span the 20 mm part at 1:5");
    for (dimension, value, paper) in [(overall, 900.0, 125.0), (thin, 600.0, 65.0)] {
        let measured = s.execute("drawing.dimension.inspect", &json!({"dimension":dimension})).unwrap();
        assert!((measured["value"].as_f64().unwrap() - value).abs() < 1e-9, "{measured}");
        let arrows = measured["layout"]["arrows"].as_array().unwrap();
        let width = (arrows[0]["tip"][0].as_f64().unwrap() - arrows[1]["tip"][0].as_f64().unwrap()).abs();
        assert!((width - paper).abs() < 1e-6, "{value} mm keeps its anchors across the break: {measured}");
    }
}
