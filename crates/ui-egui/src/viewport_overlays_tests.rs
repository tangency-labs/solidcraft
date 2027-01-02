use super::*;
use crate::{scenario::Harness, ui_kit::LayoutMode};
use solidcraft_engine::doc::ids::ObjectId;

use crate::ui_kit::toast::{
    self, Action as ToastKind, Lead as ToastLead, action_spots as toast_action_spots, action_spots_trailing as toast_action_spots_trailing,
    countdown_arc,
};

fn paint_toast(ui: &egui::Ui, free: Rect, text: String, error: bool, computing: bool) -> Option<Rect> {
    let lead = if computing { ToastLead::Spinner } else { ToastLead::Dot(error) };
    paint_toast_with(ui, free, text, lead, &[]).map(|(rect, _, _)| rect)
}

fn paint_toast_with(
    ui: &egui::Ui,
    free: Rect,
    text: String,
    lead: ToastLead,
    actions: &[(&str, ToastKind)],
) -> Option<(Rect, Option<usize>, Vec<Rect>)> {
    let place = match ToastPlace::current(ui.ctx()) {
        ToastPlace::Corner => toast::Place::Corner,
        ToastPlace::Centre => toast::Place::Centre,
    };
    toast::show(ui, free, place, text, lead, actions, Default::default()).map(|shown| (shown.rect, shown.clicked, shown.buttons))
}

fn any_popup_open(ctx: &egui::Context) -> bool {
    egui::Popup::is_any_open(ctx) || crate::ui_kit::Menu::any_open(ctx)
}

#[test]
fn details_descriptions_are_pure_and_live_edits_preserve_custom_companions() {
    use crate::ui_kit::DetailValue as V;
    let mut h = Harness::new();
    h.app.run("inspect.draft", json!({"pull":[-2,3,-4],"angle":14.5})).unwrap();
    let effect = h.app.session.status_items().remove(0);
    let before = (h.app.session.revision, h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.status_items());
    let details = crate::viewport_details::description(&h.app, &effect);
    assert_eq!(details.settings.len(), 2);
    assert_eq!(details.key.len(), 3);
    assert!(details.caption.as_ref().is_some_and(|caption| !caption.contains("Draft")));
    assert!(matches!(details.settings[0].value,V::Axis{value,..} if value[0]<0.0 && value[1]>0.0 && value[2]<0.0));
    assert_eq!((h.app.session.revision, h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.status_items()), before);
    let params = crate::viewport_details::edit_params(&h.app, &effect, "angle", &V::Angle(8.25)).unwrap();
    let original = h.app.session.analysis.unwrap();
    h.app.run(&effect.command, params).unwrap();
    match (original, h.app.session.analysis.unwrap()) {
        (solidcraft_engine::SurfaceAnalysis::Draft { pull: a, .. }, solidcraft_engine::SurfaceAnalysis::Draft { pull: b, angle }) => {
            assert_eq!(a, b);
            assert_eq!(angle, 8.25);
        }
        _ => panic!("real Draft command expected"),
    }
    h.app.run("inspect.zebra", json!({"stripes":14.5})).unwrap();
    let effect = h.app.session.status_items().remove(0);
    let settings = crate::viewport_details::description(&h.app, &effect).settings;
    assert!(settings.iter().any(|field| field.id == "stripes" && matches!(field.value,V::Slider{value,..} if value==14.5)));
    assert_eq!(
        crate::viewport_details::edit_params(&h.app, &effect, "stripes", &V::Slider { value: 18.75, min: 1.0, max: 200.0 }).unwrap()["stripes"],
        18.75
    );
    h.app.run("inspect.accessibility", json!({"direction":[1,-2,3]})).unwrap();
    let effect = h.app.session.status_items().remove(0);
    let before = h.app.session.analysis;
    for _ in 0..3 {
        crate::viewport_details::description(&h.app, &effect);
    }
    assert_eq!(h.app.session.analysis, before, "drawing never snaps arbitrary vectors to an axis");
}

/// A limit given as an expression goes on following its parameter after another setting of the
/// card is changed; a limit edited on the card is the number typed.
#[test]
fn thickness_details_keep_a_limit_that_follows_a_parameter() {
    use crate::ui_kit::DetailValue as V;
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("parameters.add", json!({"name": "wall", "expression": "2 mm"})).unwrap();
    h.app.run("inspect.thickness", json!({"min": "wall", "max": "wall * 3", "edge_margin": "wall / 4"})).unwrap();
    let limits = |h: &Harness| match h.app.session.analysis {
        Some(solidcraft_engine::SurfaceAnalysis::Thickness { min, max, edge_margin, .. }) => (min, max, edge_margin),
        _ => panic!("the analysis stays on"),
    };
    let edit = |h: &mut Harness, id: &str, value: V| {
        let effect = h.app.session.status_items().remove(0);
        let params = crate::viewport_details::edit_params(&h.app, &effect, id, &value).unwrap();
        h.app.run(&effect.command, params).unwrap();
    };
    edit(&mut h, "focus", V::Check(true));
    h.app.run("parameters.change", json!({"name": "wall", "expression": "4 mm"})).unwrap();
    assert_eq!(limits(&h), (4.0, Some(12.0), 1.0), "all three still follow");
    edit(&mut h, "max", V::Length { value: 20.0, units: "mm".into(), decimals: 2 });
    h.app.run("parameters.change", json!({"name": "wall", "expression": "2 mm"})).unwrap();
    assert_eq!(limits(&h), (2.0, Some(20.0), 0.5), "the typed limit stays, the others follow");
}

/// Thickness Analysis's card edits its thinnest and thickest wall, in mm whatever the design's
/// unit, and keeps the other: a bare number would be read in the design's unit.
#[test]
fn thickness_details_edit_each_limit_in_mm() {
    use crate::ui_kit::DetailValue as V;
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("inspect.thickness", json!({"min":2})).unwrap();
    let effect = h.app.session.status_items().remove(0);
    let details = crate::viewport_details::description(&h.app, &effect);
    assert_eq!(details.settings.len(), 6);
    assert_eq!(details.key.len(), 4);
    assert!(details.key[0].pattern, "below-min legend row is hatched");
    // Without a thickest wall the card shows where the colours end: twice the thinnest.
    assert!(matches!(details.settings[1].value, V::Check(false)));
    assert!(matches!(details.settings[2].value, V::Length { value, .. } if value == 4.0));
    // Checking the limit makes that end the thickest wall.
    assert_eq!(crate::viewport_details::edit_params(&h.app, &effect, "limit", &V::Check(true)).unwrap(), json!({"min": "2 mm", "max": "4 mm"}));
    let inch = V::Length { value: 25.4, units: "in".into(), decimals: 2 };
    let params = crate::viewport_details::edit_params(&h.app, &effect, "max", &inch).unwrap();
    assert_eq!(params, json!({"min": "2 mm", "max": "25.4 mm"}));
    h.app.run(&effect.command, params).unwrap();
    assert_eq!(
        h.app.session.analysis,
        Some(solidcraft_engine::SurfaceAnalysis::Thickness {
            min: 2.0,
            max: Some(25.4),
            method: solidcraft_engine::ThicknessMethod::Ray,
            focus: false,
            edge_margin: 0.0,
        })
    );
    let effect = h.app.session.status_items().remove(0);
    let with_max = crate::viewport_details::description(&h.app, &effect);
    assert_eq!(with_max.key.len(), 5, "above-max hatched row appears when max is set");
    assert!(with_max.key[4].pattern, "above-max legend row is hatched");
    let params = crate::viewport_details::edit_params(&h.app, &effect, "min", &V::Length { value: 1.5, units: "mm".into(), decimals: 2 }).unwrap();
    assert_eq!(params, json!({"min": "1.5 mm", "max": "25.4 mm"}));
    // Unchecking the limit takes the thickest wall away and keeps the thinnest.
    assert!(matches!(with_max.settings[1].value, V::Check(true)));
    let params = crate::viewport_details::edit_params(&h.app, &effect, "limit", &V::Check(false)).unwrap();
    assert_eq!(params, json!({"min": "2 mm"}));
    h.app.run(&effect.command, params).unwrap();
    assert_eq!(
        h.app.session.analysis,
        Some(solidcraft_engine::SurfaceAnalysis::Thickness {
            min: 2.0,
            max: None,
            method: solidcraft_engine::ThicknessMethod::Ray,
            focus: false,
            edge_margin: 0.0,
        })
    );
}

#[test]
fn overhang_details_keep_an_arbitrary_direction_when_the_angle_is_edited() {
    use crate::ui_kit::DetailValue as V;
    use solidcraft_engine::SurfaceAnalysis;

    let mut h = Harness::new();
    h.app.run("inspect.overhang", json!({"direction":[1,-2,3],"angle_tolerance_deg":0.05})).unwrap();
    let before = h.app.session.analysis.unwrap();
    let effect = h.app.session.status_items().remove(0);
    let details = crate::viewport_details::description(&h.app, &effect);
    assert_eq!(details.key.len(), 1);
    assert!(details.key[0].label.contains("45.05"), "the key uses the effective angle");
    let params =
        crate::viewport_details::edit_params(&h.app, &effect, "angle", &V::Number { value: 60.0, min: 0.0, max: 90.0, suffix: "°".into() }).unwrap();
    h.app.run(&effect.command, params).unwrap();
    let SurfaceAnalysis::Overhang { direction, .. } = before else { panic!("expected Overhang Analysis") };
    assert!(
        matches!(
            h.app.session.analysis,
            Some(SurfaceAnalysis::Overhang { direction: after, angle: 60.0, angle_tolerance_deg: 0.05 }) if (after - direction).len() < 1e-12
        ),
        "changing the angle keeps the direction and tolerance"
    );

    let effect = h.app.session.status_items().remove(0);
    let details = crate::viewport_details::description(&h.app, &effect);
    let V::Choice { options, .. } = details.settings.into_iter().find(|field| field.id == "direction").unwrap().value else {
        panic!("expected the six build directions")
    };
    let selected = options.iter().position(|option| option == "−Z").unwrap();
    let params = crate::viewport_details::edit_params(&h.app, &effect, "direction", &V::Choice { options, selected }).unwrap();
    h.app.run(&effect.command, params).unwrap();
    assert!(
        matches!(
            h.app.session.analysis,
            Some(SurfaceAnalysis::Overhang { direction, angle: 60.0, angle_tolerance_deg: 0.05 }) if direction == Vec3::new(0.0, 0.0, -1.0)
        ),
        "reversing the build direction keeps the angle and tolerance"
    );
}

#[test]
fn section_details_live_fields_reconstruct_arbitrary_plane_without_losing_companions() {
    use crate::ui_kit::DetailValue as V;
    let mut h = Harness::new();
    h.app.run("inspect.section", json!({"plane":{"origin":[12,-9,7],"normal":[-3,4,-2]},"offset":"-5 mm","flip":true,"hatch":false})).unwrap();
    let plane = |h: &Harness| h.app.session.section.first().map(|c| (c.origin, c.normal)).unwrap();
    let original = plane(&h);
    let effect = h.app.session.status_items().remove(0);
    let params = crate::viewport_details::edit_params(&h.app, &effect, "hatch", &V::Check(true)).unwrap();
    h.app.run("inspect.section", params).unwrap();
    let changed = plane(&h);
    assert!((original.0 - changed.0).len() < 1e-9 && (original.1 - changed.1).len() < 1e-9);
    assert!(h.app.session.section_hatch);
    let effect = h.app.session.status_items().remove(0);
    let details = crate::viewport_details::description(&h.app, &effect);
    let current_flip = match details.settings.iter().find(|setting| setting.id == "flip").unwrap().value {
        V::Check(value) => value,
        _ => panic!("actual flip checkbox"),
    };
    assert!(!current_flip, "the first-positive canonical normal already agrees with this actual flipped negative input");
    let params = crate::viewport_details::edit_params(&h.app, &effect, "flip", &V::Check(!current_flip)).unwrap();
    assert_eq!(params["hatch"], true);
    h.app.run("inspect.section", params).unwrap();
    let flipped = plane(&h);
    assert!((original.0 - flipped.0).len() < 1e-9);
    assert!((original.1 + flipped.1).len() < 1e-9);
    h.app.session.doc_mut().units = "in".into();
    let effect = h.app.session.status_items().remove(0);
    let params =
        crate::viewport_details::edit_params(&h.app, &effect, "offset", &V::Length { value: -25.4, units: "in".into(), decimals: 2 }).unwrap();
    let offset = |v: &serde_json::Value| {
        let o: Vec<f64> = v["plane"]["origin"].as_array().unwrap().iter().filter_map(serde_json::Value::as_f64).collect();
        let n: Vec<f64> = v["plane"]["normal"].as_array().unwrap().iter().filter_map(serde_json::Value::as_f64).collect();
        o.iter().zip(&n).map(|(o, n)| o * n).sum::<f64>()
    };
    assert!((offset(&params) + 25.4).abs() < 1e-9, "{params}");
    assert_eq!(params["replace"], h.app.session.section[0].id, "the plane shown moves, others stay");
    assert_eq!(params["hatch"], true);
    assert_eq!(params["flip"], !current_flip);
    h.app.run("inspect.section", params).unwrap();
    assert_eq!(h.app.session.section.len(), 1);
    assert!((plane(&h).1 - flipped.1).len() < 1e-9);
}

/// A saved section of two planes, XY at 10 and XZ at 15: its planes' ids and origins.
fn saved_pair() -> (Harness, impl Fn(&Harness) -> Vec<(u64, [f64; 3])>) {
    let mut h = Harness::new();
    h.app.run("inspect.section", json!({"plane":"XY","at":10})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XZ","at":15,"add":true})).unwrap();
    h.app.run("inspect.section.save", json!({"name":"Pair"})).unwrap();
    (h, |h: &Harness| h.app.session.doc.saved_sections[0].planes.iter().map(|p| (p.id, [p.origin.x, p.origin.y, p.origin.z])).collect())
}

/// Editing one plane of a saved section in the Section card keeps its others.
#[test]
fn section_details_keep_the_other_planes_of_a_saved_section() {
    use crate::ui_kit::DetailValue as V;
    let (mut h, planes) = saved_pair();
    let before = planes(&h);
    let effect = h.app.session.status_items().remove(0);
    let params =
        crate::viewport_details::edit_params(&h.app, &effect, "offset", &V::Length { value: 12.0, units: "mm".into(), decimals: 2 }).unwrap();
    h.app.run("inspect.section", params).unwrap();
    let after = planes(&h);
    assert_eq!(after.len(), 2, "{after:?}");
    assert_eq!(after[0].1, [0.0, 0.0, 12.0], "the plane edited");
    assert_eq!(after[1], before[1], "the plane left alone");
}

/// So does the Section Analysis dialog, on the section as shown and on one that is not on show.
#[test]
fn section_dialog_keeps_the_other_planes_of_a_saved_section() {
    for shown in [true, false] {
        let (mut h, planes) = saved_pair();
        let before = planes(&h);
        if !shown {
            h.app.run("inspect.section", json!({"clear":true})).unwrap();
        }
        crate::dialogs::edit_saved_section(&mut h.app, "Pair");
        h.frames(2);
        h.step(&json!({"widget":"Save"})).unwrap();
        h.frames(3);
        assert!(h.app.dialog.is_none(), "shown {shown}: Save closes the dialog");
        let after = planes(&h);
        assert_eq!(after, before, "shown {shown}");
    }
}

/// While one plane of a saved section of two is edited, the view shows the cut as Save leaves it.
#[test]
fn the_dialog_previews_one_plane_of_a_saved_section_of_two() {
    for shown in [true, false] {
        let (mut h, _) = saved_pair();
        let saved = h.app.session.doc.saved_sections[0].planes[0].clone();
        if !shown {
            h.app.run("inspect.section", json!({"clear":true})).unwrap();
        }
        crate::dialogs::edit_saved_section(&mut h.app, "Pair");
        h.frames(2);
        if let Some(crate::dialogs::Kind::Section { flip, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *flip = !*flip;
        }
        let planes = crate::viewport::section_preview(&h.app, h.app.dialog.as_ref().unwrap());
        assert!(
            planes.iter().any(|c| (c.origin - saved.origin).len() < 1e-9 && (c.normal + saved.normal).len() < 1e-9),
            "shown {shown}: the plane turned round: {planes:?}"
        );
    }
}

/// The Section card saves its edit to the saved section on show, which stays on the plane it follows.
#[test]
fn section_details_keep_a_saved_section_on_the_plane_it_follows() {
    use crate::ui_kit::DetailValue as V;
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"station","expression":"10 mm"})).unwrap();
    h.app.run("parameters.add", json!({"name":"gap","expression":"2 mm"})).unwrap();
    h.app.run("construct.plane.offset", json!({"name":"Datum","base":"XY","offset":"station"})).unwrap();
    h.app.run("inspect.section", json!({"plane":"Datum","offset":"gap","follow":true,"save":"Cut"})).unwrap();
    let edit = |h: &mut Harness, id: &str, value: V| {
        let effect = h.app.session.status_items().remove(0);
        let params = crate::viewport_details::edit_params(&h.app, &effect, id, &value).unwrap();
        h.app.run("inspect.section", params).unwrap();
    };
    let offset = |h: &Harness| h.app.session.doc.saved_sections[0].planes[0].attachment.as_ref().map(|a| a.offset.clone());
    let height = |h: &Harness| h.app.session.section[0].origin.z;
    let start = height(&h);
    edit(&mut h, "hatch", V::Check(false));
    assert_eq!(offset(&h).as_deref(), Some("gap"), "hatch lines");
    assert!(!h.app.session.section_hatch);
    assert!((height(&h) - start).abs() < 1e-9);
    let flip = h.app.session.section[0].normal.z < 0.0;
    edit(&mut h, "flip", V::Check(!flip));
    assert_eq!(offset(&h).as_deref(), Some("gap"), "flip");
    assert!((height(&h) - start).abs() < 1e-9);
    assert_eq!(h.app.session.section[0].normal.z < 0.0, !flip);
    h.app.run("parameters.change", json!({"name":"gap","expression":"4 mm"})).unwrap();
    assert!((height(&h) - start).abs() > 1.0, "the typed offset still drives the cut");
    // A new distance replaces the typed offset; the cut still follows its plane.
    edit(&mut h, "offset", V::Length { value: 25.0, units: "mm".into(), decimals: 2 });
    assert!((height(&h) - 25.0).abs() < 1e-9);
    h.app.run("parameters.change", json!({"name":"station","expression":"13 mm"})).unwrap();
    assert!((height(&h) - 28.0).abs() < 1e-9, "{}", height(&h));
}

#[test]
fn details_record_scope_preserves_mixed_limits_and_stale_targets_never_move_camera() {
    use crate::ui_kit::{DetailEvent, DetailValue as V};
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app
        .run(
            "inspect.continuity",
            json!({"edges":[[5,0,0]],"samples":5,"gap_tolerance_mm":0.002,"angle_tolerance_deg":2,"curvature_tolerance_per_mm":0.03}),
        )
        .unwrap();
    h.app
        .run(
            "inspect.continuity",
            json!({"edges":[[0,5,0]],"samples":9,"gap_tolerance_mm":0.008,"angle_tolerance_deg":4,"curvature_tolerance_per_mm":0.06,"add":true}),
        )
        .unwrap();
    let effect = h.app.session.status_items().remove(0);
    let owner = crate::viewport_status::identity(&effect);
    let rows = h.app.session.continuity_details();
    h.app.viewport_status.selected_record = Some(json!([rows[1].body, rows[1].edge]).to_string());
    h.app.session.doc_mut().units = "in".into();
    let description = crate::viewport_details::description(&h.app, &effect);
    assert_eq!(description.findings.len(), 2);
    assert!(matches!(description.settings[3].value,V::Number{value,..} if (value-0.06*25.4).abs()<1e-12));
    let params =
        crate::viewport_details::edit_params(&h.app, &effect, "samples", &V::Number { value: 11.0, min: 3.0, max: 257.0, suffix: String::new() })
            .unwrap();
    assert_eq!(params["edges"][0]["index"], rows[1].edge);
    assert_eq!(params["gap_tolerance_mm"], 0.008);
    assert_eq!(params["angle_tolerance_deg"], 4.0);
    assert_eq!(params["curvature_tolerance_per_mm"], 0.06);
    h.app.run("inspect.continuity", params).unwrap();
    assert_eq!(h.app.session.continuity.iter().find(|row| row.edge == rows[0].edge).unwrap().details, rows[0]);
    crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, DetailEvent::Action("copy".into()));
    let copied: serde_json::Value = serde_json::from_str(h.app.clipboard_text.as_deref().unwrap()).unwrap();
    assert_eq!(copied.as_array().unwrap().len(), 2);
    assert!(copied.as_array().unwrap().iter().any(|row| row["samples"] == 11));
    let target = json!([rows[1].body, rows[1].edge]).to_string();
    crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, DetailEvent::Target(target.clone()));
    assert!(h.app.session.camera.is_some(), "real view.apply is dispatched");
    h.app.run("body.rename", json!({"body":rows[1].body,"name":"Changed"})).unwrap();
    let before = h.app.session.camera;
    crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, DetailEvent::Target(target));
    assert_eq!(h.app.session.camera, before);
    let effect = h.app.session.status_items().remove(0);
    assert!(crate::viewport_details::edit_params(&h.app, &effect, "gap", &V::Length { value: 1.0, units: "in".into(), decimals: 2 }).is_none());
    assert!(crate::viewport_details::description(&h.app, &effect).findings.iter().all(|row| !row.target));
}

/// Zebra's card (#39291): the pattern is a choice in it, the light shows for the isophotes only,
/// and each edit keeps the other settings.
#[test]
fn zebra_details_switch_the_pattern_and_place_the_light() {
    use crate::ui_kit::{DetailEvent, DetailValue as V};
    use cad_values::Vec3;
    use solidcraft_engine::SurfaceAnalysis;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    let undo = h.app.session.undo.len();
    h.app.run("inspect.zebra", json!({"stripes":14.5})).unwrap();
    h.frames(3);
    let owner = crate::viewport_status::identity(&h.app.session.status_items()[0]);
    h.step(&json!({"click":{"handle":format!("viewport_status:{owner}:setting")}})).unwrap();
    h.frames(3);
    let settings = |h: &Harness| -> Vec<(String, V)> {
        let effect = h.app.session.status_items().remove(0);
        crate::viewport_details::description(&h.app, &effect).settings.into_iter().map(|field| (field.id, field.value)).collect()
    };
    let ids = |h: &Harness| settings(h).into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    // An axis row gives no rectangle of its own, so the light's row shows in how far the stripes
    // lie below the pattern.
    let stripes_below_pattern = || {
        let top = |field: &str| crate::scenario::rect_of(&format!("details:field:{field}")).map(|rect| rect.top());
        top("stripes").zip(top("pattern")).map(|(stripes, pattern)| stripes - pattern).expect("both rows are drawn")
    };
    let zebra = |light| Some(SurfaceAnalysis::Zebra { stripes: 14.5, light });
    assert_eq!(ids(&h), ["pattern", "stripes"]);
    let without_light = stripes_below_pattern();
    assert!(without_light > 0.0);

    // Choosing an entry of the dropdown sends the choice with its index.
    let pick = |h: &mut Harness, selected: usize| {
        let Some((_, V::Choice { options, .. })) = settings(h).into_iter().find(|(id, _)| id == "pattern") else { panic!("a choice") };
        assert_eq!(options, ["Reflection", "Isophotes"]);
        crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, DetailEvent::Change("pattern".into(), V::Choice { selected, options }));
        h.frames(3);
    };
    pick(&mut h, 1);
    assert_eq!(h.app.session.analysis, zebra(Some(Vec3::Z)), "the light starts along Z and the stripes stay");
    assert_eq!(ids(&h), ["pattern", "light", "stripes"]);
    assert!(stripes_below_pattern() > 1.5 * without_light, "the light's row lies between them");

    let along_x = V::Axis { value: [1.0, 0.0, 0.0], current: "X".into() };
    crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, DetailEvent::Change("light".into(), along_x));
    assert_eq!(h.app.session.analysis, zebra(Some(Vec3::X)));
    let more = V::Slider { value: 20.0, min: 1.0, max: 200.0 };
    crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, DetailEvent::Change("stripes".into(), more));
    assert_eq!(h.app.session.analysis, Some(SurfaceAnalysis::Zebra { stripes: 20.0, light: Some(Vec3::X) }), "the light stays");
    let fewer = V::Slider { value: 14.5, min: 1.0, max: 200.0 };
    crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, DetailEvent::Change("stripes".into(), fewer));

    pick(&mut h, 0);
    assert_eq!(h.app.session.analysis, zebra(None));
    assert_eq!(stripes_below_pattern(), without_light, "the light's row is gone");
    assert_eq!(h.app.session.undo.len(), undo, "a view setting makes no undo step");
}

#[test]
fn modern_details_cards_open_focus_suspend_and_close_before_effects() {
    for (command, params, field) in [
        ("inspect.draft", json!({"pull":[-1,2,3],"angle":3}), "angle"),
        ("inspect.zebra", json!({"stripes":14.5}), "stripes"),
        ("inspect.section", json!({"plane":"XY","at":4}), "offset"),
    ] {
        let mut h = Harness::new();
        h.app.run(command, params).unwrap();
        h.frames(3);
        let effect = h.app.session.status_items().remove(0);
        let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
        assert!(item.has_key && item.editable);
        h.step(&json!({"click":{"handle":format!("viewport_status:{}:setting",item.id)}})).unwrap();
        h.frames(3);
        assert!(h.app.dialog.is_none());
        assert!(crate::scenario::rect_of(&format!("details:field:{field}")).is_some());
        assert!(
            crate::ui_kit::details_field_owns_focus(&h.ctx),
            "{command}: the corresponding visible native value must own focus, actual {:?}",
            h.ctx.memory(|memory| memory.focused())
        );
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.viewport_status.open_key.is_some(), "{command}: the focused value owns the first Escape");
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.viewport_status.open_key.is_none());
        assert_eq!(h.app.session.status_items().len(), 1);
        h.step(&json!({"click":{"handle":format!("viewport_status:{}:key",item.id)}})).unwrap();
        h.call("ui.prefs", json!({"open":"Interface"}));
        h.frames(3);
        assert!(crate::scenario::rect_of("viewport_status:card").is_none(), "modern card suspended beneath Preferences");
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.viewport_status.open_key.is_some());
        assert_eq!(h.app.session.status_items().len(), 1);
        h.frames(3);
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.viewport_status.open_key.is_none());
        h.step(&json!({"key":"Escape"})).unwrap();
        assert_eq!(h.app.session.status_items().len(), 1, "an idle Escape keeps {command} by default");
        h.app.preferences.escape_closes_analyses = true;
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.session.status_items().is_empty());
    }
}

#[test]
fn details_native_value_edits_run_real_commands_without_design_history() {
    for (command, params, field, text, expected) in [
        ("inspect.draft", json!({"pull":[-2,3,-4],"angle":3.5}), "angle", "8.25", 8.25),
        ("inspect.zebra", json!({"stripes":14.5}), "stripes", "17.25", 17.25),
        ("inspect.section", json!({"plane":"XY","at":"25.4 mm","hatch":false}), "offset", "1.5", 38.1),
    ] {
        let mut h = Harness::new();
        h.app.session.doc_mut().units = "in".into();
        h.app.run(command, params).unwrap();
        h.frames(3);
        let before = (h.app.session.doc.to_json(), h.app.session.undo.len());
        let effect = h.app.session.status_items().remove(0);
        let owner = crate::viewport_status::identity(&effect);
        h.step(&json!({"click":{"handle":format!("viewport_status:{owner}:setting")}})).unwrap();
        h.frames(3);
        let rect = crate::scenario::rect_of(&format!("details:field:{field}")).unwrap();
        let at = if field == "stripes" { rect.right_center() - vec2(solidcraft_theme::Tokens::get().space_24, 0.0) } else { rect.center() };
        h.call("ui.click", json!({"x":at.x,"y":at.y,"double":true}));
        h.step(&json!({"key":"A","ctrl":true})).unwrap();
        h.step(&json!({"text":text})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(3);
        let value = match h.app.session.status_items()[0].setting {
            solidcraft_engine::status_items::StatusSetting::Draft { angle_deg, .. } => angle_deg,
            solidcraft_engine::status_items::StatusSetting::Zebra { stripes, .. } => stripes,
            solidcraft_engine::status_items::StatusSetting::Section { origin_mm, .. } => origin_mm[2],
            _ => panic!("real edited setting expected"),
        };
        assert!((value - expected).abs() < 1e-9, "native {field}: {value} instead of {expected}");
        // A section change is an undo step of its own (#8717); the design is untouched.
        let steps = usize::from(command == "inspect.section");
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (before.0, before.1 + steps));
        assert!(h.app.dialog.is_none());
    }
}

/// #25933: with value stepping on, the wheel over the Section details' Offset (it holds the
/// keyboard as the card opens) steps it as the arrow keys do, and the camera does not zoom. Off, it
/// does nothing.
#[test]
fn section_details_offset_steps_with_the_wheel_when_value_stepping_is_on() {
    let offset = |h: &Harness| match h.app.session.status_items()[0].setting {
        solidcraft_engine::status_items::StatusSetting::Section { origin_mm, .. } => origin_mm[2],
        _ => panic!("a section setting"),
    };
    for on in [true, false] {
        let mut h = Harness::new();
        h.app.preferences.step_values = on;
        h.app.run("inspect.section", json!({"plane":"XY","at":4})).unwrap();
        h.frames(3);
        let owner = crate::viewport_status::identity(&h.app.session.status_items()[0]);
        h.step(&json!({"click":{"handle":format!("viewport_status:{owner}:setting")}})).unwrap();
        h.frames(3);
        let rect = crate::scenario::rect_of("details:field:offset").unwrap();
        let (x, y) = (rect.center().x, rect.center().y);
        // The card opens with the Offset field holding the keyboard.
        let cam = h.app.cam;
        h.call("ui.scroll", json!({"x": x, "y": y, "delta": 40.0}));
        h.frames(3);
        if on {
            assert!(offset(&h) > 4.0, "a notch up steps the focused Offset, got {}", offset(&h));
            let up = offset(&h);
            h.call("ui.scroll", json!({"x": x, "y": y, "delta": -80.0}));
            h.frames(3);
            assert!(offset(&h) < up, "notches down step it back");
            assert_eq!(h.app.cam, cam, "the view did not zoom");
        } else {
            assert_eq!(offset(&h), 4.0, "stepping off leaves the Offset");
        }
    }
}

#[test]
fn section_details_offset_hover_steps_without_focus_when_value_stepping_is_on() {
    let offset = |h: &Harness| match h.app.session.status_items()[0].setting {
        solidcraft_engine::status_items::StatusSetting::Section { origin_mm, .. } => origin_mm[2],
        _ => panic!("a section setting"),
    };
    for on in [false, true] {
        let mut h = Harness::new();
        h.app.preferences.step_values = on;
        h.app.run("inspect.section", json!({"plane":"XY","at":4})).unwrap();
        h.frames(3);
        let owner = crate::viewport_status::identity(&h.app.session.status_items()[0]);
        h.step(&json!({"click":{"handle":format!("viewport_status:{owner}:setting")}})).unwrap();
        h.frames(3);
        // Surrender focus from the Offset field so we test unfocused hover-scrolling.
        if let Some(focused) = h.ctx.memory(|m| m.focused()) {
            h.ctx.memory_mut(|m| m.surrender_focus(focused));
        }
        h.frames(2);
        let rect = crate::scenario::rect_of("details:field:offset").unwrap();
        let (x, y) = (rect.center().x, rect.center().y);
        let cam = h.app.cam;
        h.call("ui.scroll", json!({"x": x, "y": y, "delta": 40.0}));
        h.frames(3);
        if on {
            assert!((offset(&h) - 4.5).abs() < 1e-6, "hover notch up steps unfocused Offset by 0.5, got {}", offset(&h));
            h.call("ui.scroll", json!({"x": x, "y": y, "delta": -80.0}));
            h.frames(3);
            assert!((offset(&h) - 3.5).abs() < 1e-6, "two hover notches down step by 1.0, got {}", offset(&h));
            assert_eq!(h.app.cam, cam, "the view did not zoom");
        } else {
            assert_eq!(offset(&h), 4.0, "stepping off leaves unfocused Offset unchanged");
        }
    }
}

#[test]
fn details_owned_dropdown_suspends_without_leaking_above_preferences_or_mode_changes() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("inspect.continuity", json!({})).unwrap();
    h.frames(3);
    let owner = crate::viewport_status::identity(&h.app.session.status_items()[0]);
    h.step(&json!({"click":{"handle":format!("viewport_status:{owner}:key")}})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":"details:field:record"}})).unwrap();
    h.frames(3);
    assert!(any_popup_open(&h.ctx));
    let before = h.app.session.continuity.clone();
    h.call("ui.prefs", json!({"open":"Interface"}));
    h.frames(3);
    assert!(!any_popup_open(&h.ctx));
    assert!(crate::scenario::rect_of("viewport_status:card").is_none());
    assert!(!h.app.viewport_status.owns_focus(&h.ctx));
    assert_eq!(h.app.session.continuity, before);
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(3);
    assert!(h.app.viewport_status.open_key.is_some());
    h.call("ui.prefs", json!({"viewport_status_details":false}));
    h.frames(3);
    assert!(h.app.viewport_status.open_key.is_none());
    assert!(!any_popup_open(&h.ctx));
    assert!(!crate::ui_kit::details_field_owns_focus(&h.ctx));
    assert_eq!(h.app.session.continuity, before);
}

#[test]
fn details_preference_and_analysis_hud_policies_are_independent() {
    for modern in [false, true] {
        for hud in [false, true] {
            let mut h = Harness::new();
            h.call("ui.prefs", json!({"viewport_status_details":modern,"viewport_analysis_status":hud,"viewport_status_summary":false}));
            h.app.run("inspect.draft", json!({"angle":3.5})).unwrap();
            h.frames(3);
            assert_eq!(crate::scenario::rect_of("analysis:legend").is_some(), !hud);
            let effect = h.app.session.status_items().remove(0);
            if hud {
                let description =
                    if modern { crate::viewport_details::description(&h.app, &effect) } else { crate::viewport_details::legacy_description(&h.app) };
                assert_eq!(description.settings.is_empty(), !modern);
                assert_eq!(description.key.len(), 3);
            }
            h.app.run("inspect.zebra", json!({"stripes":14.5})).unwrap();
            let effect = h.app.session.status_items().remove(0);
            assert_eq!(crate::viewport_status::presentation(&h.app, &effect).is_some_and(|item| item.has_key), hud && modern);
            h.app.run("inspect.section", json!({"plane":"XY"})).unwrap();
            let section = h.app.session.status_items().into_iter().find(|effect| effect.command == "inspect.section").unwrap();
            let item = crate::viewport_status::presentation(&h.app, &section).unwrap();
            assert_eq!(item.has_key, modern);
            crate::viewport_status::dispatch(&mut h.app, vec![crate::ui_kit::StatusAction::Edit(item.id)]);
            assert_eq!(h.app.dialog.is_some(), !modern);
            assert_eq!(h.app.viewport_status.open_key.is_some(), modern);
        }
    }
}

/// #39158: the Thickness card shows its whole colour key as it opens, the row of the thickest walls
/// too, in a window with room for it. In a low window it scrolls. It never covers the navigation bar.
#[test]
fn the_thickness_card_shows_its_whole_key_where_there_is_room() {
    for (height, whole) in [(900, true), (420, false)] {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width": 1440, "height": height}));
        h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10})).unwrap();
        h.app.run("inspect.thickness", json!({})).unwrap();
        h.frames(3);
        let effect = h.app.session.status_items().remove(0);
        let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
        h.step(&json!({"click": {"handle": format!("viewport_status:{}:key", item.id)}})).unwrap();
        h.frames(4);
        let rows = crate::viewport_details::description(&h.app, &effect).key.len();
        let last = crate::scenario::rect_of(&format!("details:key:{}", rows - 1)).unwrap();
        let body = crate::scenario::rect_of("details:body").unwrap();
        let card = crate::scenario::rect_of("viewport_status:card").unwrap();
        let bar = h.app.viewport.layout.as_ref().unwrap().navigation;
        assert_eq!(last.bottom() <= body.bottom() + 1.0, whole, "{height}: the last of {rows} rows {last:?} in {body:?}");
        assert!(bar.is_positive() && card.bottom() <= bar.top(), "{height}: {card:?} over {bar:?}");
    }
}

#[test]
fn details_findings_and_readout_scroll_inside_with_fixed_caption_and_actions() {
    for theme in ["light", "dark"] {
        for vision in ["off", "protan", "deutan", "tritan"] {
            for (preset, counter) in [("details_findings", "details:findings_visible"), ("details_readout", "details:readout_visible")] {
                let mut h = Harness::new();
                h.call("ui.prefs", json!({"theme":theme,"color_vision":vision}));
                let before = (h.app.session.doc.to_json(), h.app.session.revision, h.app.session.status_items());
                h.call("ui.status_fixture", json!({"preset":preset}));
                h.frames(3);
                h.step(&json!({"click":{"handle":"viewport_status:details:key"}})).unwrap();
                h.frames(3);
                assert_eq!(crate::scenario::count_of(counter), Some(6.0));
                let caption = crate::scenario::rect_of("details:caption").unwrap();
                let actions = crate::scenario::rect_of("details:actions").unwrap();
                let body = crate::scenario::rect_of("details:body").unwrap();
                let card = crate::scenario::rect_of("viewport_status:card").unwrap();
                let viewport = h.app.viewport.layout.as_ref().unwrap().viewport;
                assert!(card.height() <= viewport.height() * 0.6 + 1.0, "{theme}/{vision}/{preset}: {card:?}");
                let camera = h.app.cam;
                h.call("ui.scroll", json!({"x":body.center().x,"y":body.center().y,"delta":-1800}));
                h.frames(3);
                assert_eq!(h.app.cam, camera, "scrolling a card must not zoom the CAD view");
                assert_eq!(crate::scenario::rect_of("details:caption").unwrap(), caption);
                assert_eq!(crate::scenario::rect_of("details:actions").unwrap(), actions);
                h.step(&json!({"click":{"handle":"details:show_all"}})).unwrap();
                h.frames(3);
                assert_eq!(crate::scenario::count_of(counter), Some(9.0), "Show all must expose backed rows");
                assert_eq!(
                    (h.app.session.doc.to_json(), h.app.session.revision, h.app.session.status_items()),
                    before,
                    "clearly separate specimens never create production results"
                );
            }
        }
    }
}

#[test]
fn details_outside_close_returns_live_owner_focus_and_replacement_reconciles() {
    let mut h = Harness::new();
    h.app.run("inspect.draft", json!({"angle":3})).unwrap();
    h.frames(3);
    let owner = crate::viewport_status::identity(&h.app.session.status_items()[0]);
    h.step(&json!({"click":{"handle":format!("viewport_status:{owner}:key")}})).unwrap();
    h.frames(3);
    let viewport = h.app.viewport.layout.as_ref().unwrap().viewport;
    let outside = viewport.right_bottom() - vec2(60.0, 60.0);
    h.call("ui.click", json!({"x":outside.x,"y":outside.y}));
    h.frames(3);
    assert!(h.app.viewport_status.open_key.is_none());
    assert!(h.app.viewport_status.owns_focus(&h.ctx), "focus returns to the still-present arrow");
    h.step(&json!({"click":{"handle":format!("viewport_status:{owner}:key")}})).unwrap();
    h.frames(3);
    h.app.run("inspect.zebra", json!({"stripes":14.5})).unwrap();
    h.frames(3);
    assert!(h.app.viewport_status.open_key.is_none());
    assert!(matches!(h.app.session.analysis,Some(solidcraft_engine::SurfaceAnalysis::Zebra{stripes, ..}) if stripes==14.5));
    assert!(crate::scenario::rect_of("viewport_status:card").is_none());
}

#[test]
fn details_document_identity_releases_equal_slot_owners_and_native_buffers() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("inspect.draft", json!({"angle":3})).unwrap();
    h.frames(3);
    let uid = h.app.session.uid;
    let owner = crate::viewport_status::identity(&h.app.session.status_items()[0]);
    h.step(&json!({"click":{"handle":format!("viewport_status:{owner}:setting")}})).unwrap();
    h.frames(3);
    assert!(crate::ui_kit::details_field_owns_focus(&h.ctx));
    h.call("ui.documents", json!({"action":"new"}));
    h.app.run("solid.box", json!({"length":20,"width":10,"height":10})).unwrap();
    h.app.run("inspect.draft", json!({"angle":7})).unwrap();
    h.frames(3);
    assert_ne!(h.app.session.uid, uid);
    assert_eq!(
        crate::viewport_status::identity(&h.app.session.status_items()[0]),
        owner,
        "equal command/slot identities really exercise document ownership"
    );
    assert!(h.app.viewport_status.open_key.is_none());
    assert!(!crate::ui_kit::details_field_owns_focus(&h.ctx));
    h.step(&json!({"click":{"handle":format!("viewport_status:{owner}:setting")}})).unwrap();
    h.frames(3);
    assert!(crate::ui_kit::details_field_owns_focus(&h.ctx));
    h.call("ui.documents", json!({"action":"switch","index":0}));
    h.frames(3);
    assert_eq!(h.app.session.uid, uid);
    assert!(h.app.viewport_status.open_key.is_none());
    assert!(!any_popup_open(&h.ctx));
    assert!(matches!(h.app.session.analysis,Some(solidcraft_engine::SurfaceAnalysis::Draft{angle,..}) if angle==3.0));
}

#[test]
fn details_grouped_continuity_key_contains_the_actual_sharp_and_gap_tokens() {
    for theme in ["light", "dark"] {
        for vision in ["off", "protan", "deutan", "tritan"] {
            let mut h = Harness::new();
            h.call("ui.prefs", json!({"theme":theme,"color_vision":vision}));
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            h.app.run("inspect.continuity", json!({})).unwrap();
            h.frames(3);
            let effect = h.app.session.status_items().remove(0);
            let details = crate::viewport_details::description(&h.app, &effect);
            let key = &details.key[2];
            let tokens = solidcraft_theme::Tokens::get();
            assert_eq!(key.value, "12");
            assert_eq!(key.colour, tokens.continuity[2], "actual cube creases use the Sharp scene token");
            assert_eq!(key.pattern_colour, Some(tokens.continuity[3]), "the grouped key also carries the actual Gap scene token");
            assert!(key.pattern);
            assert!(h.app.session.continuity_details().iter().all(|row| row.verdict == solidcraft_engine::status_details::ContinuityVerdict::Sharp));
        }
    }
}

#[test]
fn details_tool_and_native_record_menu_each_keep_the_first_escape() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.start("inspect.continuity");
    h.frames(3);
    let owner = crate::viewport_status::identity(&h.app.session.status_items()[0]);
    h.step(&json!({"click":{"handle":format!("viewport_status:{owner}:key")}})).unwrap();
    h.frames(3);
    assert!(h.app.tool.is_some());
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.tool.is_none());
    assert!(h.app.viewport_status.open_key.is_some());
    assert!(!h.app.session.continuity.is_empty());
    h.step(&json!({"click":{"handle":"details:field:record"}})).unwrap();
    h.frames(3);
    assert!(any_popup_open(&h.ctx));
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(!any_popup_open(&h.ctx));
    assert!(h.app.viewport_status.open_key.is_some());
    assert!(!h.app.session.continuity.is_empty());
}

#[test]
fn details_summary_owner_anchors_and_count_changes_release_stale_cards() {
    let mut h = summary_three_effects();
    h.step(&json!({"click":{"handle":"viewport_status:summary"}})).unwrap();
    h.frames(3);
    let effect = h.app.session.status_items().into_iter().find(|effect| effect.command == "inspect.section").unwrap();
    let owner = crate::viewport_status::identity(&effect);
    h.step(&json!({"click":{"handle":format!("viewport_status:{owner}:item")}})).unwrap();
    h.frames(2);
    h.step(&json!({"click":{"handle":format!("viewport_status:{owner}:key")}})).unwrap();
    h.frames(3);
    let badge = crate::scenario::rect_of("viewport_status:summary").unwrap();
    let outline = crate::scenario::rect_of("viewport_status:row").unwrap();
    let card = crate::scenario::rect_of("viewport_status:card").unwrap();
    assert!(outline.contains_rect(badge), "interactive target {badge:?} inside visible owner outline {outline:?}");
    assert!(
        (outline.left() - card.left()).abs() < 1.0 && card.top() > outline.bottom(),
        "visible owner {outline:?}, target {badge:?}, card {card:?}"
    );
    assert!(!any_popup_open(&h.ctx));
    h.app.run("inspect.continuity", json!({"clear":true})).unwrap();
    h.frames(3);
    assert!(h.app.viewport_status.open_key.is_none());
    assert!(crate::scenario::rect_of("viewport_status:card").is_none());
    assert!(!h.app.session.section.is_empty() && h.app.session.analysis.is_some());
}

#[test]
fn viewport_status_specimens_clear_and_open_keys_without_engine_changes() {
    let mut h = Harness::new();
    h.call("ui.status_fixture", json!({"preset":"row"}));
    h.frames(4);
    let zebra = crate::scenario::rect_of("viewport_status:zebra:item").unwrap();
    let section = crate::scenario::rect_of("viewport_status:section:item").unwrap();
    assert!(zebra.right() < section.left());
    assert!((zebra.center().y - section.center().y).abs() < 1.0, "single row: {zebra:?}, {section:?}");
    assert!(crate::scenario::rect_of("viewport_status:zebra:key").is_none());
    assert!(h.app.session.analysis.is_none());
    h.step(&json!({"click":{"handle":"viewport_status:zebra:close"}})).unwrap();
    h.frames(2);
    assert!(crate::scenario::rect_of("viewport_status:zebra:item").is_none());
    assert!(crate::scenario::rect_of("viewport_status:section:item").is_some());
    h.call("ui.status_fixture", json!({"preset":"key"}));
    h.frames(4);
    h.step(&json!({"click":{"handle":"viewport_status:draft:key"}})).unwrap();
    h.frames(3);
    let item = crate::scenario::rect_of("viewport_status:draft:item").unwrap();
    let card = crate::scenario::rect_of("viewport_status:card").unwrap();
    assert!(card.top() > item.bottom());
    assert!((card.left() - item.left()).abs() < 1.0);
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(2);
    assert!(crate::scenario::rect_of("viewport_status:card").is_none(), "focused Ghost key toggles with Enter");
    h.step(&json!({"key":"Space"})).unwrap();
    h.frames(2);
    assert!(crate::scenario::rect_of("viewport_status:card").is_some(), "focused Ghost key toggles with Space");
}

#[test]
fn viewport_status_kinds_keep_shape_outline_and_typography_across_themes() {
    use crate::ui_kit::{StatusItem, StatusKind, StatusPresentation, viewport_status_item};
    let previous = (solidcraft_theme::is_dark(), solidcraft_theme::vision());
    assert_ne!(StatusKind::Mode.icon(), StatusKind::Result.icon());
    assert_ne!(StatusKind::Result.icon(), StatusKind::Attention.icon());
    for dark in [false, true] {
        for vision in solidcraft_theme::ColorVision::ALL {
            solidcraft_theme::set_dark(dark);
            solidcraft_theme::set_vision(vision);
            let t = Tokens::get();
            for (kind, outline) in [(StatusKind::Mode, t.accent), (StatusKind::Result, t.border), (StatusKind::Attention, t.warning)] {
                let ctx = crate::fonts::test_context();
                let item = StatusItem {
                    id: "test".into(),
                    kind,
                    name: "Draft".into(),
                    setting: "Z · 1°".into(),
                    has_key: true,
                    editable: false,
                    clear_key: None,
                };
                let output = crate::test_support::frame(&ctx, egui::RawInput::default(), |ui| {
                    viewport_status_item(ui, &item, &mut StatusPresentation::default());
                });
                let (mut border, mut mono, mut name) = (false, false, false);
                for shape in &output.shapes {
                    crate::test_support::each_shape(&shape.shape, &mut |shape| match shape {
                        Shape::Rect(rect) if rect.fill == t.overlay && rect.stroke.color == outline => border = true,
                        Shape::Text(text) if text.galley.job.text == item.setting => {
                            mono = text.galley.job.sections.first().is_some_and(|s| s.format.font_id.family == egui::FontFamily::Monospace);
                        }
                        Shape::Text(text) if text.galley.job.text == item.name => {
                            name = text
                                .galley
                                .job
                                .sections
                                .first()
                                .is_some_and(|s| s.format.font_id == crate::ui_kit::type_face::semibold(t.font_label));
                        }
                        _ => {}
                    });
                }
                assert!(border && mono && name, "{dark:?} {vision:?} {kind:?}: outline {border}, mono {mono}, name {name}");
            }
        }
    }
    solidcraft_theme::set_dark(previous.0);
    solidcraft_theme::set_vision(previous.1);
}

#[test]
fn viewport_status_every_part_is_centred_within_its_pill_in_every_theme() {
    use crate::ui_kit::{StatusItem, StatusKind, StatusPresentation, viewport_status_item};
    let previous = (solidcraft_theme::is_dark(), solidcraft_theme::vision());
    for dark in [false, true] {
        for vision in solidcraft_theme::ColorVision::ALL {
            solidcraft_theme::set_dark(dark);
            solidcraft_theme::set_vision(vision);
            for kind in [StatusKind::Mode, StatusKind::Result, StatusKind::Attention] {
                for (name, setting, has_key, editable) in [
                    ("Zebra", "12 stripes", false, false),
                    ("A longer surface analysis name", "R 1234.5 mm", true, false),
                    ("Mass centre", "", false, false),
                    ("Draft", "Z · 1°", true, true),
                ] {
                    let ctx = crate::fonts::test_context();
                    let item =
                        StatusItem { id: "centred".into(), kind, name: name.into(), setting: setting.into(), has_key, editable, clear_key: None };
                    let output = crate::test_support::frame(&ctx, egui::RawInput::default(), |ui| {
                        viewport_status_item(ui, &item, &mut StatusPresentation::default());
                    });
                    let pill = crate::scenario::rect_of("viewport_status:centred:item").unwrap();
                    let centre = pill.center().y;
                    let mut parts = vec!["icon", "name", "close", "close_glyph"];
                    if !setting.is_empty() {
                        parts.push("setting");
                    }
                    if has_key {
                        parts.extend(["key", "key_glyph"]);
                    }
                    for part in parts {
                        let rect = crate::scenario::rect_of(&format!("viewport_status:centred:{part}")).unwrap();
                        assert!((rect.center().y - centre).abs() <= 0.5, "{dark:?} {vision:?} {kind:?} {name} {part}: {rect:?}, pill {pill:?}");
                        assert!(pill.contains_rect(rect), "{part} stays inside its pill");
                    }
                    let mut text_centres = Vec::new();
                    for shape in &output.shapes {
                        crate::test_support::each_shape(&shape.shape, &mut |shape| {
                            if let Shape::Text(text) = shape
                                && (text.galley.job.text == name || (!setting.is_empty() && text.galley.job.text == setting))
                            {
                                text_centres.push(text.pos.y + text.galley.size().y / 2.0);
                            }
                        });
                    }
                    assert_eq!(text_centres.len(), if setting.is_empty() { 1 } else { 2 });
                    assert!(
                        text_centres.iter().all(|y| (*y - centre).abs() <= 0.5),
                        "painted text must share the pill centre: {text_centres:?}, {pill:?}"
                    );
                }
            }
        }
    }
    solidcraft_theme::set_dark(previous.0);
    solidcraft_theme::set_vision(previous.1);
}

// These tests inspect shapes without submitting their texture uploads to a renderer.
#[test]
fn viewport_status_close_hover_has_a_theme_fill_and_native_space_action_in_every_mode() {
    use crate::ui_kit::{StatusAction, StatusItem, StatusKind, StatusPresentation, viewport_status_item};

    fn paint(
        ctx: &egui::Context,
        item: &StatusItem,
        state: &mut StatusPresentation,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Option<StatusAction>) {
        let mut action = None;
        let mut output = crate::test_support::frame(ctx, egui::RawInput { events, focused: true, ..Default::default() }, |ui| {
            action = viewport_status_item(ui, item, state).1;
        });
        output.textures_delta.clear();
        (output, action)
    }

    fn has_hover_fill(output: &egui::FullOutput, target: Rect, t: Tokens) -> bool {
        let mut found = false;
        for shape in &output.shapes {
            crate::test_support::each_shape(&shape.shape, &mut |shape| {
                // The status actions are round (#13265): the hover fill is a circle on the target.
                if let Shape::Circle(circle) = shape {
                    found |= circle.center == target.center() && circle.fill == t.hover && circle.radius * 2.0 <= target.width() + 0.5;
                }
            });
        }
        found
    }

    let previous = (solidcraft_theme::is_dark(), solidcraft_theme::vision());
    for dark in [false, true] {
        for vision in solidcraft_theme::ColorVision::ALL {
            solidcraft_theme::set_dark(dark);
            solidcraft_theme::set_vision(vision);
            let t = Tokens::get();
            let ctx = crate::fonts::test_context();
            let item = StatusItem {
                id: "hover".into(),
                kind: StatusKind::Mode,
                name: "Zebra".into(),
                setting: "12 stripes".into(),
                has_key: false,
                editable: false,
                clear_key: None,
            };
            let mut state = StatusPresentation::default();
            let (rest, action) = paint(&ctx, &item, &mut state, vec![]);
            let close = crate::scenario::rect_of("viewport_status:hover:close").unwrap();
            assert!(action.is_none());
            assert!(!has_hover_fill(&rest, close, t), "rest must stay quiet: {dark:?} {vision:?}");
            let (hover, action) = paint(&ctx, &item, &mut state, vec![egui::Event::PointerMoved(close.center())]);
            assert!(action.is_none(), "hover cannot clear the item");
            assert!(has_hover_fill(&hover, close, t), "close must expose its token hover target: {dark:?} {vision:?}");
            assert_eq!(hover.platform_output.cursor_icon, egui::CursorIcon::PointingHand);
            paint(&ctx, &item, &mut state, crate::test_support::pointer(close.center(), true));
            let (_, clicked) = paint(&ctx, &item, &mut state, crate::test_support::pointer(close.center(), false));
            assert_eq!(clicked, Some(StatusAction::Clear(item.id.clone())));
            let (_, keyboard) = paint(&ctx, &item, &mut state, crate::test_support::key(egui::Key::Space));
            assert_eq!(keyboard, Some(StatusAction::Clear(item.id.clone())), "hover decoration must preserve native Space activation");
        }
    }
    solidcraft_theme::set_dark(previous.0);
    solidcraft_theme::set_vision(previous.1);
}

fn draw(ctx: &egui::Context, paint: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
    let mut output = ctx.run_ui(egui::RawInput::default(), paint);
    output.textures_delta.clear();
    output
}

#[test]
fn swap_visibility_hatches_only_the_edges_of_each_view() {
    let ctx = egui::Context::default();
    let rect = egui::Rect::from_min_max(egui::pos2(32.0, 40.0), egui::pos2(512.0, 360.0));
    let inside = rect.shrink(solidcraft_theme::Tokens::view().space_6 + 1.0);
    let output = draw(&ctx, |ui| crate::ui_kit::present::viewport_overlay::swapped_visibility(ui.painter(), rect));
    let mut edges = [false; 4];
    for clipped in &output.shapes {
        if let Shape::LineSegment { points: [a, b], .. } = &clipped.shape {
            assert!(rect.contains(*a) && rect.contains(*b));
            let bounds = egui::Rect::from_two_pos(*a, *b);
            assert!(!inside.intersects(bounds));
            edges[0] |= bounds.right() < inside.left();
            edges[1] |= bounds.left() > inside.right();
            edges[2] |= bounds.bottom() < inside.top();
            edges[3] |= bounds.top() > inside.bottom();
        }
    }
    assert_eq!(edges, [true; 4]);
}

fn sketch_stroke(shape: &Shape, color: Color32) -> bool {
    match shape {
        Shape::LineSegment { stroke, .. } => stroke.color == color,
        Shape::Path(path) => matches!(path.stroke.color, egui::epaint::ColorMode::Solid(c) if c == color),
        Shape::Vec(shapes) => shapes.iter().any(|s| sketch_stroke(s, color)),
        _ => false,
    }
}

#[test]
fn compass_keeps_signed_targets_hover_and_clicks_at_both_scales() {
    for mode in [LayoutMode::Floating, LayoutMode::Docked] {
        for scale in [1.0, 2.0] {
            let mut h = Harness::new();
            h.call("ui.set", json!({"layout": mode}));
            h.call("ui.prefs", json!({"ui_scale": scale}));
            h.app.preferences.navigation.look_at_anim = false;
            h.settle();
            let outer = crate::scenario::rect_of("axis_view:outer").unwrap();
            assert_eq!(outer.size(), vec2(116.0, 116.0));
            for (name, direction) in [("x", Vec3::X), ("-x", -Vec3::X), ("y", Vec3::Y), ("-y", -Vec3::Y), ("z", Vec3::Z), ("-z", -Vec3::Z)] {
                h.call("ui.view", json!({"view":"home"}));
                h.settle();
                let centre = outer.center() - vec2(0.0, crate::viewport::AXIS_CENTER_LIFT);
                let tips = axis_tips(&h.app.cam, centre);
                let (r, u, _) = h.app.cam.basis();
                let p = centre + vec2((direction.dot(r) * 38.0 * 0.84) as f32, -(direction.dot(u) * 38.0 * 0.84) as f32);
                assert_eq!(crate::scenario::handle_at(&format!("axis_view:{name}")), Some(p));
                for offset in [vec2(0.0, 0.0), vec2(14.9, 0.0), vec2(15.1, 0.0)] {
                    let sample = p + offset;
                    let expected = tips.iter().enumerate().rev().find(|(_, tip)| tip.2.distance(sample) <= 15.0).map(|(i, _)| i);
                    assert_eq!(axis_hit(&tips, sample), expected);
                    h.call("ui.move", json!({"x":sample.x,"y":sample.y}));
                    assert_eq!(crate::scenario::count_of("axis_view_highlights"), Some(f64::from(u8::from(expected.is_some()))));
                    if let Some(i) = expected {
                        assert!(crate::scenario::handle_at(&format!("axis_view_hover:{}", tips[i].0)).is_some());
                    }
                }
                h.call("ui.click", json!({"x":p.x,"y":p.y}));
                assert!(h.app.cam.back().dist(direction) < 1e-5, "{mode:?}, {scale}, {name}");
                let p = crate::scenario::handle_at(&format!("axis_view:{name}")).unwrap();
                h.call("ui.click", json!({"x":p.x,"y":p.y}));
                assert!(h.app.cam.back().dist(-direction) < 1e-5);
                assert_eq!(crate::scenario::rect_of("axis_view:outer"), Some(outer));
            }
        }
    }
}

#[test]
fn compass_negative_ends_are_hollow_and_positive_ends_are_chunkier() {
    for dark in [false, true] {
        let t = Tokens::themed(dark, solidcraft_theme::ColorVision::Off);
        for (name, direction, positive) in [("x", Vec3::X, true), ("-x", -Vec3::X, false)] {
            let ctx = crate::fonts::test_context();
            let c = pos2(100.0, 100.0);
            let original = c + vec2(38.0, 0.0);
            let painted = c + (original - c) * 0.84;
            let output = draw(&ctx, |ui| {
                solidcraft_look::compass::axis_tip_scaled(ui.painter(), c, name, direction.into(), painted, 0.5, false, t, 1.0);
            });
            let circles: Vec<_> = output.shapes.iter().filter_map(|s| if let Shape::Circle(c) = &s.shape { Some(c) } else { None }).collect();
            let end = circles.iter().find(|circle| circle.center == painted).unwrap();
            if positive {
                assert_eq!(end.fill, t.axis_x);
                assert_eq!(end.radius, 11.0);
                let letters: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        Shape::Text(text) if text.galley.text() == "X" => Some(text),
                        _ => None,
                    })
                    .collect();
                assert_eq!(letters.len(), 1, "each axis letter is painted once");
                let letter = letters[0];
                assert_eq!(letter.galley.job.sections[0].format.font_id, crate::ui_kit::type_face::bold(Tokens::get().font_compass));
                assert_eq!(letter.pos.x.fract(), 0.0);
                assert_eq!(letter.pos.y.fract(), 0.0);
            } else {
                assert_eq!(end.fill, Color32::TRANSPARENT);
                assert_eq!(end.stroke.width, 2.4);
                assert_eq!(end.radius, 4.8);
                assert!(!output.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(_))));
            }
            for shape in &output.shapes {
                if let Shape::LineSegment { points, stroke } = &shape.shape {
                    assert!(points[1].distance(painted) >= end.radius - 0.001, "shaft must stop at the ring");
                    assert!(stroke.width >= 2.5);
                }
            }
            assert!(painted.distance(c) + end.radius < 49.5 - 3.0);
        }
    }
}

#[test]
fn import_limit_actions_reveal_the_field_from_home_and_the_view_without_changing_it() {
    use solidcraft_engine::io::limits;
    for (home, handle) in [(true, "home:error_action"), (false, "toast:import_settings")] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "en".into();
        crate::prefs::open_at(&mut h.app, crate::prefs::PAGE_GENERAL);
        h.frames(5);
        crate::prefs::reveal_preference(&mut h, "dialog:section:FILES");
        h.step(&json!({"click": {"handle": "dialog:section:FILES"}})).unwrap();
        h.frames(3);
        assert!(crate::scenario::rect_of("prefs:max_step_file_mb").is_none());
        h.step(&json!({"click": {"handle": "prefs:cancel"}})).unwrap();
        h.frames(3);
        assert!(!h.app.prefs_window.shell.open);
        h.app.home.open = home;
        let old = h.app.preferences.max_step_file_mb;
        let error = format!("part.step: {}", limits::too_large(limits::Kind::Step, 600 * limits::MB));
        h.app.set_status(error.clone(), true);
        h.frames(3);
        assert!(crate::scenario::handle_at(handle).is_some(), "{handle}");
        h.app.prefs_window.shell.filter = "unrelated search".into();
        h.step(&json!({"click": {"handle": handle}})).unwrap();
        h.frames(5);
        let window = &h.app.prefs_window.shell;
        assert!(window.open && window.filter.is_empty());
        assert_eq!(window.section, crate::prefs::PAGE_GENERAL);
        let outlined = crate::scenario::handle_at("prefs:revealed").unwrap();
        let row = crate::scenario::rect_of("prefs:max_step_file_mb").unwrap();
        assert!(crate::scenario::rect_of("prefs:page_body").unwrap().contains(row.center()));
        let group = crate::scenario::rect_of("dialog:row:File size limits: STEP and import").unwrap();
        assert!(group.center().distance(outlined) < 1.0);
        assert_eq!(h.app.preferences.max_step_file_mb, old);
        assert!(h.app.messages.iter().any(|message| message.text == error));
    }
}

#[test]
fn status_toast_keeps_the_messages_handle_and_opens_the_message_history() {
    for mode in [LayoutMode::Floating, LayoutMode::Docked] {
        for error in [false, true] {
            for sketch in [false, true] {
                let mut h = Harness::new();
                h.call("ui.set", json!({"layout": mode}));
                if sketch {
                    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
                    h.app.start("sketch.line");
                }
                h.app.set_status("Viewport message", error);
                h.frames(2);
                let toast = crate::scenario::rect_of("toast").unwrap();
                let chip = crate::scenario::handle_at("status:chip").unwrap();
                assert_eq!(chip, toast.center());
                h.call("ui.click", json!({"x": chip.x, "y": chip.y}));
                h.frames(2);
                assert!(h.app.messages.open, "{mode:?}, error={error}: the toast opens Messages");
                assert!(crate::scenario::handle_at("messages:copy").is_some());
                let out = h.call("ui.messages", json!({}));
                let message = out["result"]["messages"].as_array().unwrap().last().unwrap();
                assert_eq!(message["text"], "Viewport message");
                assert_eq!(message["error"], error);
            }
        }
    }
}

/// The running tool's own hint lies over the view it takes points in: a click on it places the
/// Line's point there instead of opening Messages. Its × still closes it, and once no tool is
/// running a click on it opens Messages as on any other status.
#[test]
fn a_click_on_the_running_tools_hint_goes_to_the_tool() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.settle(); // the turn to the sketch plane
    h.app.start("sketch.line");
    h.frames(2);
    let points = |h: &Harness| h.app.tool.as_ref().map(|tool| tool.pts.len());
    h.step(&json!({"click": {"handle": "toast:status:close"}})).unwrap();
    h.frames(2);
    assert!(h.app.status.is_none(), "the × closes the hint");
    assert_eq!(points(&h), Some(0), "the × is not the tool's");
    h.app.set_tool_hint(crate::tools::hint("sketch.line"));
    h.frames(2);
    h.step(&json!({"click": {"handle": "status:chip"}})).unwrap();
    h.frames(2);
    assert_eq!(points(&h), Some(1), "the click placed the line's first point");
    assert!(!h.app.messages.open, "the click is not the hint's");
    h.app.tool = None;
    h.app.set_tool_hint(crate::tools::hint("sketch.line"));
    h.frames(2);
    h.step(&json!({"click": {"handle": "status:chip"}})).unwrap();
    h.frames(2);
    assert!(h.app.messages.open, "with no tool running the hint opens Messages");
}

/// An export refused for a design of a few hundred mesh bodies shows its refusal in the toast
/// (#25828): the refusal named every mesh, a message too tall for the toast, which then showed
/// nothing, so the export seemed to end silently.
#[test]
fn a_refused_export_of_many_meshes_shows_its_refusal() {
    let mut h = Harness::new();
    let dir = std::env::temp_dir().join(format!("solidcraft-many-meshes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // 312 tetrahedra, an OBJ object (a mesh body) each, as a mesh model imported from 3DS.
    let mut obj = String::new();
    for k in 0..312 {
        let (x, y, b) = ((k % 20) * 3, (k / 20) * 3, 4 * k);
        obj += &format!("o Mesh{:03}\nv {x} {y} 0\nv {} {y} 0\nv {x} {} 0\nv {x} {y} 1\n", k + 1, x + 1, y + 1);
        for [p, q, r] in [[1, 3, 2], [1, 2, 4], [2, 3, 4], [3, 1, 4]] {
            obj += &format!("f {} {} {}\n", b + p, b + q, b + r);
        }
    }
    let path = dir.join("many.obj");
    std::fs::write(&path, obj).unwrap();
    h.app.run("file.insert_mesh", json!({"path": path.to_string_lossy()})).unwrap();
    let refused = h.app.run("file.export", json!({"path": dir.join("many.step").to_string_lossy()})).unwrap_err();
    let _ = std::fs::remove_dir_all(&dir);
    h.frames(2);
    let (text, _, error) = h.app.status.clone().unwrap();
    assert!(error && text.contains("Convert Mesh"), "{text}");
    assert!(crate::scenario::rect_of("toast").is_some(), "the refusal shows in the toast: {text}");
    assert!(refused.contains("the 312 bodies to export are all meshes") && refused.contains("and 309 more"), "{refused}");
}

#[test]
fn toast_stays_in_free_content_above_history_and_navigation() {
    for mode in [LayoutMode::Floating, LayoutMode::Docked] {
        for scale in [1.0, 2.0] {
            let mut h = Harness::new();
            h.call("ui.set", json!({"layout": mode}));
            h.call("ui.prefs", json!({"ui_scale": scale}));
            h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
            for (width, height) in [(1400, 900), (900, 720), (700, 475), (320, 240), (1, 1)] {
                h.call("ui.resize", json!({"width":width,"height":height}));
                for dialog in [false, true] {
                    if dialog {
                        h.app.start("solid.fillet");
                    } else {
                        h.app.dialog = None;
                    }
                    h.app.status = Some(("Viewport message".into(), h.app.status_now_ms(), false));
                    h.frames(3);
                    let Some(layout) = h.app.viewport.layout.as_ref() else {
                        assert_eq!((width, height), (1, 1), "only a window without a viewport skips notices");
                        assert!(crate::scenario::rect_of("toast").is_none());
                        continue;
                    };
                    let content = crate::shell::content_rect(&h.app, layout.viewport);
                    let mut obstacles = crate::shell::covered_rects(&h.app);
                    obstacles.extend([layout.navigation, layout.axis_view]);
                    // The default place: the bottom of the corner column (#7893), in the view the
                    // bottom navigation leaves: #19655 lifts window messages above it by the
                    // navigation's height + NAV_BOTTOM + space_8 (owner-approved).
                    let mut view = crate::shell::bottom_readout_rect(&h.app, content);
                    if h.app.preferences.navigation_bar.edge == crate::ui_kit::NavigationEdge::Bottom {
                        let clearance = crate::ui_kit::NavigationMetrics::for_size(h.app.preferences.navigation_bar.size).height()
                            + crate::ui_kit::NAV_BOTTOM
                            + solidcraft_theme::Tokens::get().space_8;
                        view.max.y = (view.bottom() - clearance).max(view.top());
                    }
                    let free = corner_free(view, &obstacles);
                    // Under a tool's window that ends above the corner, the corner itself where
                    // the toast fits there (#27918).
                    let band = super::corner_band(view, &obstacles);
                    if let Some(toast) = crate::scenario::rect_of("toast") {
                        assert!(toast.is_finite() && toast.is_positive());
                        assert!(content.contains_rect(toast), "{mode:?}, {scale}, {width}x{height}: {toast:?}");
                        for obstacle in &obstacles {
                            assert!(!toast.intersect(*obstacle).is_positive(), "{toast:?} intersects {obstacle:?}");
                        }
                        let at = |f: Rect| (toast.right() - f.right()).abs() < 0.01 && (toast.bottom() - f.bottom()).abs() < 0.01;
                        assert!(at(free) || band.is_some_and(at), "against the column's right and bottom: {toast:?} {free:?} {band:?}");
                    } else {
                        assert!(free.width() < 200.0 || free.height() < 40.0, "toast unexpectedly absent: {free:?}");
                    }
                }
            }
            h.call("ui.resize", json!({"width":900,"height":720}));
            h.app.status = Some(("Expired".into(), h.app.status_now_ms() - 6001.0, true));
            h.frame();
            assert!(h.app.status.is_none());
            assert!(crate::scenario::rect_of("toast").is_none());
        }
    }
}

#[test]
fn toast_card_uses_shell_tokens_wraps_and_rejects_hostile_rects() {
    let ctx = crate::fonts::test_context();
    let t = Tokens::get();
    let free = Rect::from_min_size(pos2(30.0, 30.0), vec2(200.0, 200.0));
    for (error, computing) in [(false, false), (true, false), (false, true)] {
        let output = draw(&ctx, |ui| {
            let r = paint_toast(ui, free, "A message that wraps across several short lines".into(), error, computing).unwrap();
            assert!(free.contains_rect(r));
            assert!(r.height() > 35.0);
            for bad in [
                Rect::NOTHING,
                Rect::EVERYTHING,
                Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0)),
                Rect::from_min_size(Pos2::ZERO, vec2(41.0, 1.0)),
                Rect::from_min_max(pos2(f32::MAX * 0.75, 0.0), pos2(f32::MAX, 100.0)),
                Rect::from_min_size(Pos2::ZERO, vec2(f32::NAN, 90.0)),
            ] {
                assert!(paint_toast(ui, bad, "Message".into(), error, computing).is_none());
            }
        });
        fn card(shape: &Shape, t: Tokens) -> bool {
            match shape {
                Shape::Rect(r) => r.fill == t.panel && r.stroke.color == t.border && r.corner_radius == t.radius_md.into(),
                Shape::Vec(shapes) => shapes.iter().any(|s| card(s, t)),
                _ => false,
            }
        }
        assert!(output.shapes.iter().any(|s| card(&s.shape, t)));
        if !computing {
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, Shape::Circle(c) if c.radius == 3.0 && c.fill == if error { t.error } else { t.text }))
            );
        }
    }
}

/// A 3D line's end picked for a constraint is ringed where it stands in the world, as a planar
/// sketch point is.
#[test]
fn a_3d_point_picked_for_a_constraint_is_ringed() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    let line = h.app.run("sketch.line3d", json!({"points":[[0, 5, 3],[8, 6, 7]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view":"home"}));
    h.settle();
    let proj = display_proj(&h.app);
    for cmd in ["sketch.constraint.coincident", "sketch.constraint.perpendicular"] {
        let mut tool = crate::tools::Tool::for_command(cmd).unwrap();
        tool.picks = vec![format!("{line}@1")];
        let at = proj.to_screen(Vec3::new(8.0, 6.0, 7.0)).unwrap();
        let output = draw(&h.ctx, |ui| crate::tools::preview(&h.app, &tool, ui.painter(), &proj));
        assert!(
            output.shapes.iter().any(|s| matches!(&s.shape, Shape::Circle(c) if c.radius == 6.0 && c.center.distance(at) < 0.5)),
            "{cmd}: the picked 3D point has no ring"
        );
    }
}

#[test]
fn a_3d_point_picked_by_click_for_a_constraint_is_ringed() {
    for cmd in ["sketch.constraint.coincident", "sketch.constraint.perpendicular"] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
        let line = h.app.run("sketch.line3d", json!({"points":[[0,5,3],[8,6,7]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
        h.call("ui.view", json!({"view":"home"}));
        h.app.start(cmd);
        h.settle();
        let proj = display_proj(&h.app);
        // Away from the ends Perpendicular still takes the line itself.
        if cmd == "sketch.constraint.perpendicular" {
            let middle = proj.to_screen(Vec3::new(4.0, 5.5, 5.0)).unwrap();
            h.step(&json!({"move":[middle.x,middle.y]})).unwrap();
            h.step(&json!({"click":[middle.x,middle.y]})).unwrap();
            assert_eq!(h.app.tool.as_ref().unwrap().picks, vec![line.clone()]);
            h.app.tool.as_mut().unwrap().picks.clear();
            h.settle();
        }
        let at = proj.to_screen(Vec3::new(0.0, 5.0, 3.0)).unwrap();
        h.step(&json!({"move":[at.x,at.y]})).unwrap();
        h.step(&json!({"click":[at.x,at.y]})).unwrap();
        h.step(&json!({"move":[at.x + 60.0,at.y + 60.0]})).unwrap();
        let tool = h.app.tool.as_ref().unwrap();
        assert_eq!(tool.picks, vec![format!("{line}@0")], "{cmd}");
        let proj = display_proj(&h.app);
        let at = proj.to_screen(Vec3::new(0.0, 5.0, 3.0)).unwrap();
        let output = draw(&h.ctx, |ui| crate::tools::preview(&h.app, tool, ui.painter(), &proj));
        assert!(
            output.shapes.iter().any(|s| matches!(&s.shape, Shape::Circle(c) if c.radius == 6.0 && c.center.distance(at) < 0.5)),
            "{cmd}: clicked endpoint has no ring"
        );
    }
}

#[test]
fn sketch_previews_selection_band_and_number_focus_follow_sketch_accent() {
    for mode in [LayoutMode::Floating, LayoutMode::Docked] {
        for dark in [false, true] {
            let mut h = Harness::new();
            h.call("ui.set", json!({"layout":mode}));
            h.call("ui.prefs", json!({"theme":if dark {"dark"} else {"light"}}));
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.call("ui.view", json!({"view":"top"}));
            h.settle();
            let proj = display_proj(&h.app);
            let t = Tokens::get();
            for cmd in ["sketch.line", "sketch.rectangle.two_point", "sketch.circle.center", "sketch.spline.fit_point"] {
                let mut tool = crate::tools::Tool::for_command(cmd).unwrap();
                tool.pts.push((Vec2::ZERO, None));
                tool.hover = Some((Vec2::new(20.0, 8.0), None));
                let output = draw(&h.ctx, |ui| crate::tools::preview(&h.app, &tool, ui.painter(), &proj));
                assert!(
                    output.shapes.iter().any(|s| match &s.shape {
                        Shape::LineSegment { stroke, .. } => stroke.color == t.sketch_accent,
                        Shape::Path(p) => matches!(p.stroke.color, egui::epaint::ColorMode::Solid(color) if color == t.sketch_accent),
                        _ => false,
                    }),
                    "{cmd}: no Sketch preview stroke"
                );
            }
            let mut extended = crate::tools::Tool::for_command("sketch.line").unwrap();
            extended.kind = crate::tools::Kind::Ext;
            extended.pts.push((Vec2::ZERO, None));
            extended.hover = Some((Vec2::new(20.0, 8.0), None));
            let output = draw(&h.ctx, |ui| crate::sketch_tools::preview(&h.app, &extended, ui.painter(), &proj));
            assert!(output.shapes.iter().any(|s| sketch_stroke(&s.shape, t.sketch_accent)));
            for sketch in [false, true] {
                for crossing in [false, true] {
                    let bx = BoxSel { rect: Rect::from_min_size(pos2(20.0, 20.0), vec2(100.0, 80.0)), crossing, lasso: Vec::new() };
                    let output = draw(&h.ctx, |ui| paint_box_selection(ui.painter(), &bx, sketch));
                    let color = if sketch {
                        t.sketch_accent
                    } else if crossing {
                        t.box_crossing
                    } else {
                        t.box_window
                    };
                    assert!(output.shapes.iter().any(|s| match &s.shape {
                        Shape::Rect(r) => r.stroke.color == color,
                        Shape::Vec(shapes) => shapes.iter().any(|s| matches!(s, Shape::LineSegment { stroke, .. } if stroke.color == color)),
                        _ => false,
                    }));
                }
            }
            h.app.ui.tab = "MODEL".into(); // A sketch remains open when another ribbon tab is selected.
            h.app.tool = crate::tools::Tool::for_command("sketch.line");
            h.app.publish_tab_accent(&h.ctx);
            let output = draw(&h.ctx, |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut String::from("20")));
                r.request_focus();
                solidcraft_theme::TabAccent::number_focus(ui, &r);
            });
            assert!(output.shapes.iter().any(|s| matches!(&s.shape, Shape::Rect(r) if r.stroke.color == t.sketch_accent)));
        }
    }
}

#[test]
fn three_dimensional_sketch_rubber_band_uses_sketch_accent() {
    for mode in [LayoutMode::Floating, LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout": mode}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.app.start("sketch.line");
        h.settle();
        h.step(&json!({"click":{"world":[0,0,0]}})).unwrap();
        h.step(&json!({"move":{"world":[20,8,0]}})).unwrap();
        let proj = display_proj(&h.app);
        let output = draw(&h.ctx, |ui| {
            assert!(crate::sketch3d::preview(&h.app, h.app.tool.as_ref().unwrap(), ui.painter(), &proj));
        });
        assert!(output.shapes.iter().any(|s| sketch_stroke(&s.shape, Tokens::get().sketch_accent)));
    }
}

#[test]
fn a_hovered_compass_end_turns_white_and_its_letter_takes_the_axis_colour() {
    for dark in [false, true] {
        let t = Tokens::themed(dark, solidcraft_theme::ColorVision::Off);
        for (name, direction, positive) in [("x", Vec3::X, true), ("-x", -Vec3::X, false)] {
            let ctx = crate::fonts::test_context();
            let c = pos2(100.0, 100.0);
            let original = c + vec2(38.0, 0.0);
            let painted = c + (original - c) * 0.84;
            let output = draw(&ctx, |ui| {
                solidcraft_look::compass::axis_tip_scaled(ui.painter(), c, name, direction.into(), painted, 0.5, true, t, 1.0);
            });
            let circles: Vec<_> = output.shapes.iter().filter_map(|s| if let Shape::Circle(c) = &s.shape { Some(c) } else { None }).collect();
            assert!(circles.iter().any(|circle| circle.center == painted && circle.fill == t.on_accent), "{name}: the hovered end is filled white");
            if !dark {
                // White would vanish on the light compass: an axis-coloured outline keeps it visible.
                assert!(
                    circles.iter().any(|circle| circle.center == painted && circle.stroke.color == t.axis_x && circle.stroke.width >= 2.0),
                    "{name}: the hovered end is outlined in its axis colour on the light theme"
                );
            }
            let letters: Vec<_> = output.shapes.iter().filter_map(|s| if let Shape::Text(text) = &s.shape { Some(text) } else { None }).collect();
            if positive {
                assert!(
                    !letters.is_empty()
                        && letters
                            .iter()
                            .all(|text| text.override_text_color == Some(t.axis_x)
                                || text.galley.job.sections.iter().all(|s| s.format.color == t.axis_x)),
                    "the letter takes the axis colour"
                );
            } else {
                assert!(letters.is_empty());
            }
        }
    }
}

#[test]
fn compass_circle_grabs_on_hover_and_the_home_chip_points() {
    let mut h = Harness::new();
    h.call("ui.set", json!({"layout": "floating"}));
    h.settle();
    let outer = crate::scenario::rect_of("axis_view:outer").unwrap();
    let centre = outer.center() - vec2(0.0, crate::viewport::AXIS_CENTER_LIFT);
    // A point inside the circle that is clear of every axis end and of the home chip.
    let probe = centre + vec2(-36.0, 30.0);
    h.call("ui.move", json!({"x": probe.x, "y": probe.y}));
    h.settle();
    assert_eq!(h.output.cursor_icon, egui::CursorIcon::Grab, "an open hand over the circle");
    let home = crate::scenario::handle_at("axis_view:home").unwrap();
    h.call("ui.move", json!({"x": home.x, "y": home.y}));
    h.settle();
    assert_eq!(h.output.cursor_icon, egui::CursorIcon::PointingHand, "a pointer on the home chip");
    h.call("ui.move", json!({"x": centre.x - 200.0, "y": centre.y + 200.0}));
    h.settle();
    assert_ne!(h.output.cursor_icon, egui::CursorIcon::Grab, "no hand away from the compass");
}

/// At the bottom centre (the `centre` preference, the place before #7893) the status and computing
/// toasts keep the size and place they always had: the text's size plus 40 by 16, centred at the
/// bottom of the free rect.
#[test]
fn the_shared_toast_draws_old_callers_exactly_as_before() {
    let ctx = crate::fonts::test_context();
    ToastPlace::Centre.publish(&ctx);
    for width in [200.0_f32, 300.0, 500.0, 900.0] {
        let free = Rect::from_min_size(pos2(10.0, 20.0), vec2(width, 200.0));
        for (error, computing) in [(false, false), (true, false), (false, true)] {
            draw(&ctx, |ui| {
                let t = Tokens::get();
                let text = "A message that is long enough to wrap in the narrow cases, and not in the wide ones".to_string();
                let galley =
                    ui.painter().layout(text.clone(), crate::ui_kit::type_face::medium(t.font_label), t.text, (free.width() - 40.0).min(440.0));
                let size = galley.size() + vec2(40.0, 16.0);
                let expected = Rect::from_center_size(pos2(free.center().x, free.bottom() - size.y * 0.5), size);
                let got = paint_toast(ui, free, text, error, computing);
                if size.x > free.width() || size.y > free.height() {
                    assert!(got.is_none());
                } else {
                    assert_eq!(got, Some(expected), "width {width} error {error} computing {computing}");
                }
            });
        }
    }
}

/// The toast's buttons stay inside its card at narrow widths, and do nothing while an issue report
/// holds CAD input.
#[test]
fn toast_buttons_wrap_inside_the_card_and_are_dead_behind_an_issue_report() {
    let labels = [("Calibrate…", ToastKind::Primary), ("Use Direct Driver", ToastKind::Secondary), ("Never show again", ToastKind::Dismiss)];
    for width in [260.0_f32, 360.0, 600.0, 1000.0] {
        for blocked in [false, true] {
            crate::ui_kit::set_input_blocked(blocked);
            let ctx = crate::fonts::test_context();
            let free = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 300.0));
            let run = |events: Vec<egui::Event>| {
                let mut seen = None;
                let mut output = ctx.run_ui(egui::RawInput { events, screen_rect: Some(free), focused: true, ..Default::default() }, |ui| {
                    seen = paint_toast_with(ui, free, "Your 3D mouse isn't calibrated.".into(), ToastLead::Dot(false), &labels);
                });
                output.textures_delta.clear();
                seen
            };
            run(vec![]);
            let (card, _, _) = run(vec![]).unwrap_or_else(|| panic!("width {width}: no card"));
            assert!(free.contains_rect(card), "width {width}: {card:?}");
            let mut hits = Vec::new();
            for step_x in 1..12 {
                for step_y in 1..16 {
                    let at = pos2(card.left() + card.width() * step_x as f32 / 12.0, card.top() + card.height() * step_y as f32 / 16.0);
                    run(vec![egui::Event::PointerMoved(at)]);
                    run(vec![egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: Default::default(),
                    }]);
                    let clicked = run(vec![egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: Default::default(),
                    }]);
                    if let Some((_, Some(index), _)) = clicked {
                        hits.push(index);
                    }
                }
            }
            crate::ui_kit::set_input_blocked(false);
            if blocked {
                assert!(hits.is_empty(), "width {width}: a button worked behind a report: {hits:?}");
            } else {
                hits.sort_unstable();
                hits.dedup();
                assert_eq!(hits, [0, 1, 2], "width {width}: every button can be clicked inside the card");
            }
        }
    }
}

/// The toast's buttons group by purpose and wrap as whole groups: the main action first, then the
/// alternative, then the dismissals; no button stands alone on a row while its group-mate fits.
#[test]
fn toast_buttons_group_by_purpose_and_wrap_as_groups() {
    use ToastKind::{Dismiss, Primary, Secondary};
    let four = [(110.0, Primary), (220.0, Secondary), (60.0, Dismiss), (140.0, Dismiss)];
    let three = [(110.0, Primary), (60.0, Dismiss), (140.0, Dismiss)];
    for card in [260.0_f32, 360.0, 460.0, 560.0, 700.0, 1000.0] {
        let row_width = (card - 40.0).min(440.0);
        for buttons in [&four[..], &three[..]] {
            let spots = toast_action_spots(buttons, row_width, 8.0, 28.0);
            let widest = buttons.iter().map(|b| b.0).fold(0.0, f32::max);
            // Nothing leaves the row (a button wider than the row is cut to it by the painter), and none overlaps.
            for (i, spot) in spots.iter().enumerate() {
                assert!(spot.left() >= 0.0 && spot.right() <= row_width.max(widest) + 0.01, "card {card}: {spot:?}");
                for other in &spots[i + 1..] {
                    assert!(!spot.intersects(*other), "card {card}: {spot:?} overlaps {other:?}");
                }
            }
            // The primary is first: top left, and no button is above it or left of it on its row.
            assert!(spots.iter().all(|s| s.top() > spots[0].top() || s.left() >= spots[0].left()), "card {card}: primary first");
            let mut rows: std::collections::BTreeMap<i32, usize> = Default::default();
            for spot in &spots {
                *rows.entry(spot.top() as i32).or_default() += 1;
            }
            // Whole groups fit the row: then no row has a button on its own, except the primary of the
            // three-button set (its group is only itself).
            let group_fits = if buttons.len() == 4 { 110.0 + 8.0 + 220.0 <= row_width } else { 140.0 + 8.0 + 60.0 <= row_width };
            if group_fits {
                let singles = rows.values().filter(|&&n| n == 1).count();
                assert!(singles <= usize::from(buttons.len() == 3), "card {card}, {} buttons: a button is left alone: {rows:?}", buttons.len());
            }
            if row_width >= 110.0 + 8.0 + 220.0 + 8.0 + 60.0 + 8.0 + 140.0 {
                assert_eq!(rows.len(), 1, "card {card}: one row when everything fits");
            }
        }
    }
}

#[test]
fn bottom_readouts_clear_floating_history_on_the_first_frame() {
    let mut h = Harness::new();
    // The corner legend remains available through the analysis HUD compatibility setting.
    h.app.preferences.viewport_analysis_status = false;
    h.app.home.open = false;
    h.app.ui.layout = LayoutMode::Floating;
    h.app.preferences.timeline_left = false;
    h.app.preferences.show_frame_rate = true;
    for command in ["inspect.draft", "inspect.accessibility", "inspect.curvature_map"] {
        h.app.session.analysis = None;
        h.app.run(command, json!({})).unwrap();
        for shown in [false, true, false, true] {
            h.app.ui.show_timeline = shown;
            h.frame();
            let viewport = h.app.viewport.layout.as_ref().unwrap().viewport;
            let history = crate::scenario::rect_of("history:card");
            assert_eq!(history.is_some(), shown);
            for name in ["analysis:legend", "viewport:frame_rate"] {
                let readout = crate::scenario::rect_of(name).unwrap();
                assert!(viewport.contains_rect(readout), "{name}: {readout:?}");
                if let Some(history) = history {
                    assert!(!readout.intersects(history), "{name}: {readout:?} overlaps {history:?}");
                } else {
                    assert!((readout.bottom() - (viewport.bottom() - 12.0)).abs() < 0.01);
                }
            }
        }
    }
    h.app.session.analysis = None;
    h.app.run("inspect.draft", json!({})).unwrap();
    // Start with a measured floating card, then switch without a settling frame.
    h.app.ui.layout = LayoutMode::Floating;
    h.app.ui.show_timeline = true;
    h.frame();
    h.app.ui.layout = LayoutMode::Docked;
    h.frame();
    let history = crate::scenario::rect_of("history:strip").unwrap();
    for name in ["analysis:legend", "viewport:frame_rate"] {
        let readout = crate::scenario::rect_of(name).unwrap();
        assert!(!readout.intersects(history));
        assert!((readout.bottom() - (history.top() - solidcraft_theme::Tokens::get().space_8 - 12.0)).abs() < 0.01);
    }
}

/// With the status bar on, the bottom readouts end above it: the bar is window chrome spanning
/// the window's bottom edge, so a readout pinned to the view's bottom sits behind it (#22911).
#[test]
fn bottom_readouts_clear_the_status_bar() {
    let mut h = Harness::new();
    // The corner legend remains available through the analysis HUD compatibility setting.
    h.app.preferences.viewport_analysis_status = false;
    h.app.home.open = false;
    h.app.ui.layout = LayoutMode::Floating;
    h.app.preferences.timeline_left = false;
    h.app.ui.show_timeline = false;
    h.app.preferences.show_frame_rate = true;
    h.app.run("inspect.draft", json!({})).unwrap();
    h.call("ui.prefs", json!({"status_bar": true}));
    h.settle();
    let bar = crate::scenario::rect_of("status:bar").expect("the status bar is drawn");
    let viewport = h.app.viewport.rect.unwrap();
    for name in ["analysis:legend", "viewport:frame_rate"] {
        let readout = crate::scenario::rect_of(name).unwrap();
        assert!(viewport.contains_rect(readout), "{name}: {readout:?} outside {viewport:?}");
        assert!(!readout.intersects(bar), "{name}: {readout:?} under the bar {bar:?}");
        assert!(
            (readout.bottom() - (bar.top() - solidcraft_theme::Tokens::get().space_8 - 12.0)).abs() < 0.01,
            "{name}: {readout:?} just above the bar {bar:?}"
        );
    }
}

#[test]
fn continuity_legend_clears_floating_history() {
    let mut h = Harness::new();
    h.app.preferences.viewport_status_details = false;
    h.app.ui.layout = LayoutMode::Floating;
    h.app.preferences.timeline_left = false;
    h.app.ui.show_timeline = true;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
    h.app.start("inspect.continuity");
    h.frame();
    let legend = crate::scenario::rect_of("continuity_legend").unwrap();
    let history = crate::scenario::rect_of("history:card").unwrap();
    assert!(!legend.intersects(history), "{legend:?} overlaps {history:?}");
}

#[test]
fn left_history_sidebar_leaves_bottom_readouts_at_the_bottom() {
    let mut h = Harness::new();
    // The corner legend remains available through the analysis HUD compatibility setting.
    h.app.preferences.viewport_analysis_status = false;
    h.app.home.open = false;
    h.app.ui.layout = LayoutMode::Floating;
    h.app.run("view.history_layout", json!({"dock":"left"})).unwrap();
    h.app.preferences.show_frame_rate = true;
    h.app.ui.show_timeline = true;
    h.app.run("inspect.draft", json!({})).unwrap();
    h.frame();
    let viewport = h.app.viewport.layout.as_ref().unwrap().viewport;
    let history = crate::scenario::rect_of("history:vertical").expect("left History");
    for name in ["analysis:legend", "viewport:frame_rate"] {
        let readout = crate::scenario::rect_of(name).unwrap();
        assert!((readout.bottom() - (viewport.bottom() - 12.0)).abs() < 0.01, "{name}: {readout:?} in {viewport:?}");
        assert!(!readout.intersects(history), "{name}: {readout:?} under History {history:?}");
    }
    for command in ["inspect.accessibility", "inspect.curvature_map"] {
        h.app.run(command, json!({})).unwrap();
        h.frame();
        let legend = crate::scenario::rect_of("analysis:legend").unwrap();
        assert!(!legend.intersects(history), "{command}: {legend:?} under History {history:?}");
        assert!(legend.left() >= history.right() - 0.5, "{command}: legend stays right of History");
    }
}

/// The frame-rate readout and its details sit just left of a pane over the view's bottom-right
/// corner (the Assistant), follow it as it opens, changes width and closes, and stay in the
/// visible view; with the pane on the left they keep the corner (#6755).
#[test]
fn frame_rate_readout_stays_beside_a_right_pane() {
    use crate::scenario::{handle_at, rect_of};
    for mode in [LayoutMode::Floating, LayoutMode::Docked] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.set", json!({"layout": mode}));
        h.app.preferences.show_frame_rate = true;
        h.app.preferences.frame_rate_details = true;
        h.app.preferences.agent_chat_side = "right".into();
        h.frames(3);
        let in_corner = |h: &Harness| {
            let viewport = h.app.viewport.layout.as_ref().unwrap().viewport;
            let readout = rect_of("viewport:frame_rate").expect("the readout is drawn");
            assert!((readout.right() - (viewport.right() - 12.0)).abs() < 0.01, "{mode:?}: {readout:?} in {viewport:?}");
        };
        in_corner(&h);
        // The Assistant's narrowest, a middle and its widest width.
        for width in [280.0, 480.0, 760.0] {
            h.call("ui.agent_chat", json!({"open": true, "picker": false, "side": "right", "width": width}));
            h.frames(3);
            let viewport = h.app.viewport.layout.as_ref().unwrap().viewport;
            let pane = rect_of("agent_chat:panel").expect("the Assistant is drawn");
            let readout = rect_of("viewport:frame_rate").expect("the readout is drawn");
            assert!(viewport.contains_rect(readout), "{mode:?}, {width}: {readout:?} outside {viewport:?}");
            assert!(readout.right() <= pane.left() - 12.0 + 0.01, "{mode:?}, {width}: {readout:?} under {pane:?}");
            if mode == LayoutMode::Floating {
                let frame = h.app.universal_panel_frame().unwrap();
                let section = frame.layout.sections.iter().find(|section| section.instance.0 == "assistant").unwrap();
                let card = crate::panel_runtime::egui_rect(section.outer);
                assert!((readout.right() - (card.left() - 12.0)).abs() < 0.01, "{width}: {readout:?} not just left of {card:?}");
            }
            for covered in crate::shell::covered_rects(&h.app) {
                assert!(!readout.intersects(covered), "{mode:?}, {width}: {readout:?} under {covered:?}");
            }
            let details = handle_at("viewport:frame_details").expect("the details are drawn");
            assert!(viewport.contains(details) && details.x < pane.left(), "{mode:?}, {width}: details at {details:?}, pane {pane:?}");
        }
        h.call("ui.agent_chat", json!({"open": false}));
        h.frames(3);
        assert!(rect_of("agent_chat:panel").is_none());
        in_corner(&h);
        // On the left the pane leaves the corner free.
        h.call("ui.agent_chat", json!({"open": true, "side": "left"}));
        h.frames(3);
        assert!(rect_of("agent_chat:panel").is_some());
        in_corner(&h);
    }
}

/// The Curvature Comb tool's options card (Comb length, Teeth) shows while the tool runs, and
/// moving either slider draws the combs already shown again: their teeth as long as the length
/// says (a multiple of the automatic length), as many as Teeth says. Using the card picks nothing.
#[test]
fn comb_options_draw_the_combs_shown_again() {
    use crate::sketch_tools::{comb_options, shown_combs};
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 20})).unwrap();
    h.settle();
    h.step(&json!({"start": "inspect.curvature_comb"})).unwrap();
    h.frame();
    assert!(crate::scenario::rect_of("comb_options").is_some(), "the options card is drawn");
    assert_eq!((comb_options().length, comb_options().teeth), (1.0, 40));
    h.step(&json!({"click": {"world": [10, 0, 20]}})).unwrap();
    let combs = shown_combs(&h.app);
    assert_eq!(combs.len(), 1, "{:?}", h.app.status);
    assert_eq!(combs[0].len(), 40);
    let tooth = |c: &[[cad_values::Vec3; 2]]| c[0][0].dist(c[0][1]);
    let auto = tooth(&combs[0]);
    assert!(auto > 0.0);
    let slider = |name: &str| crate::scenario::rect_of(&format!("dialog:slider_track:{name}")).unwrap_or_else(|| panic!("no slider {name}"));
    // Comb length to its right end: 8 × the automatic length.
    let track = slider("ui.comb_length");
    h.step(&json!({"drag": [[track.center().x, track.center().y], [track.right() + 40.0, track.center().y]]})).unwrap();
    h.frame();
    assert_eq!(comb_options().length, 8.0);
    let combs = shown_combs(&h.app);
    assert_eq!(combs.len(), 1, "the card's drag picked nothing");
    assert!((tooth(&combs[0]) - 8.0 * auto).abs() < 1e-9 * auto, "{} vs 8 × {auto}", tooth(&combs[0]));
    // Teeth to its left end: 4.
    let track = slider("ui.comb_teeth");
    h.step(&json!({"drag": [[track.center().x, track.center().y], [track.left() - 40.0, track.center().y]]})).unwrap();
    h.frame();
    assert_eq!(comb_options().teeth, 4);
    let combs = shown_combs(&h.app);
    assert_eq!((combs.len(), combs[0].len()), (1, 4));
    // Esc puts the tool and its card down; the combs stay on.
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(h.app.tool.is_none() && crate::scenario::rect_of("comb_options").is_none());
    assert_eq!(shown_combs(&h.app).len(), 1, "Esc keeps the combs");
    assert!(crate::toolbar::shows_pressed(&h.app, "inspect.curvature_comb"), "Esc keeps the analysis on");
    // With escape_closes_analyses, Esc ends the tool and turns the combs off, as before.
    h.app.run("inspect.curvature_comb", json!({"clear": true})).unwrap();
    h.app.preferences.escape_closes_analyses = true;
    h.step(&json!({"start": "inspect.curvature_comb"})).unwrap();
    h.frame();
    h.step(&json!({"click": {"world": [10, 0, 20]}})).unwrap();
    assert_eq!(shown_combs(&h.app).len(), 1, "{:?}", h.app.status);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(shown_combs(&h.app).is_empty() && crate::scenario::rect_of("comb_options").is_none());
    assert!(!crate::toolbar::shows_pressed(&h.app, "inspect.curvature_comb"), "Esc turned the analysis off");
}

/// Every comb shown shares one scale: the tool combs each new pick together with those already
/// shown, so tooth lengths compare across curves. An R5 edge's teeth are twice an R10 edge's,
/// after either pick and after the options change.
#[test]
fn combs_shown_together_share_one_scale() {
    use crate::sketch_tools::{CombOptions, set_comb_options, shown_combs};
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 20})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [30, 0, 0], "radius": 10, "height": 20})).unwrap();
    h.settle();
    h.step(&json!({"start": "inspect.curvature_comb"})).unwrap();
    h.frame();
    h.step(&json!({"click": {"world": [0, 5, 20]}})).unwrap();
    h.step(&json!({"click": {"world": [30, 10, 20]}})).unwrap();
    let ratio = |h: &Harness| {
        let combs = shown_combs(&h.app);
        assert_eq!(combs.len(), 2, "{:?}", h.app.status);
        let tooth = |c: &[[cad_values::Vec3; 2]]| c[0][0].dist(c[0][1]);
        tooth(&combs[0]) / tooth(&combs[1])
    };
    assert!((ratio(&h) - 2.0).abs() < 1e-9, "{}", ratio(&h));
    set_comb_options(&mut h.app, CombOptions { length: 3.0, teeth: 12 });
    assert!((ratio(&h) - 2.0).abs() < 1e-9, "{}", ratio(&h));
    assert_eq!(shown_combs(&h.app)[1].len(), 12);
}

/// The tool takes a 3D sketch curve with the click that takes a flat one, in an open sketch: a comb
/// on each, at one scale, so the teeth of a 3D arc of radius 5 are twice those of a circle of
/// radius 10. The comb of the arc shows its new shape after a point moves.
#[test]
fn a_click_on_a_3d_sketch_curve_combs_it() {
    use crate::sketch_tools::shown_combs;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create3d", json!({})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
    // Radius 5 about (30, 0, 8), its middle point on top.
    let arc = json!({"start": [25, 0, 8], "through": [30, 0, 13], "end": [35, 0, 8]});
    let arc = h.app.run("sketch.arc3d", arc).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view": "home"}));
    h.settle();
    h.step(&json!({"start": "inspect.curvature_comb"})).unwrap();
    h.frame();
    let half = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    h.step(&json!({"click": {"world": [half, half, 0]}})).unwrap();
    h.step(&json!({"click": {"world": [30, 0, 13]}})).unwrap();
    let combs = shown_combs(&h.app);
    assert_eq!(combs.len(), 2, "{:?}", h.app.status);
    let tooth = |c: &[[Vec3; 2]]| c[0][0].dist(c[0][1]);
    // A flat curve's curvature is a difference quotient, good to about 1e-9.
    assert!((tooth(&combs[1]) / tooth(&combs[0]) - 2.0).abs() < 1e-7, "{} and {}", tooth(&combs[0]), tooth(&combs[1]));
    // The middle point 2 mm up on a chord of 10: (25 + 4)/4 = 7.25 mm.
    h.app.run("sketch.move3d", json!({"wire": arc, "index": 1, "to": [30, 0, 10]})).unwrap();
    h.settle();
    let combs = shown_combs(&h.app);
    assert!((tooth(&combs[1]) / tooth(&combs[0]) - 10.0 / 7.25).abs() < 1e-7, "{} and {}", tooth(&combs[0]), tooth(&combs[1]));
}

/// The view analysis buttons are one toggle group, reflecting the session's one analysis on:
/// Curvature Comb on shows it pressed (through another dialog too); its button again turns it off
/// and clears the combs; Zebra on turns the comb off, and Zebra again leaves none on.
#[test]
fn view_analysis_buttons_are_one_toggle_group() {
    use crate::sketch_tools::shown_combs;
    use crate::toolbar::shows_pressed;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 20})).unwrap();
    h.settle();
    let (comb, zebra) = ("inspect.curvature_comb", "inspect.zebra");
    let active = |h: &mut Harness| h.app.run("inspect.analysis", json!({})).unwrap()["active"].clone();
    // Comb on, then off with its button again.
    h.step(&json!({"start": comb})).unwrap();
    h.frame();
    assert!(shows_pressed(&h.app, comb) && !shows_pressed(&h.app, zebra));
    assert_eq!(active(&mut h), json!(comb));
    h.step(&json!({"click": {"world": [0, 10, 20]}})).unwrap();
    assert_eq!(shown_combs(&h.app).len(), 1, "{:?}", h.app.status);
    h.step(&json!({"start": comb})).unwrap();
    h.frame();
    assert!(shown_combs(&h.app).is_empty() && h.app.tool.is_none() && !shows_pressed(&h.app, comb));
    assert_eq!(active(&mut h), json!(null));
    // Comb on again; it stays on, pressed, while another dialog is open.
    h.step(&json!({"start": comb})).unwrap();
    h.step(&json!({"click": {"world": [0, 10, 20]}})).unwrap();
    h.step(&json!({"start": "solid.fillet"})).unwrap();
    h.frame();
    assert!(h.app.dialog.is_some() && h.app.tool.is_none());
    assert!(shows_pressed(&h.app, comb) && shown_combs(&h.app).len() == 1);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frame();
    // Zebra on: the comb goes off and its combs go.
    h.step(&json!({"start": zebra})).unwrap();
    h.frame();
    assert!(shows_pressed(&h.app, zebra) && !shows_pressed(&h.app, comb));
    assert!(shown_combs(&h.app).is_empty());
    assert_eq!(active(&mut h), json!(zebra));
    // Comb on: Zebra goes off.
    h.step(&json!({"start": comb})).unwrap();
    h.frame();
    assert!(shows_pressed(&h.app, comb) && !shows_pressed(&h.app, zebra) && h.app.session.analysis.is_none());
    // Zebra on, then off: none is on.
    h.step(&json!({"start": zebra})).unwrap();
    h.step(&json!({"start": zebra})).unwrap();
    h.frame();
    assert!(!shows_pressed(&h.app, zebra) && !shows_pressed(&h.app, comb));
    assert_eq!(active(&mut h), json!(null));
}

/// The View angles readout (#6032) sits under the orientation gizmo only while View ▸ View angles
/// is on, follows the view live with its projection, and its card turns the view to typed angles
/// through `view.apply`, without touching the design or its history.
#[test]
fn view_angles_readout_shows_only_when_on_and_applies_typed_angles() {
    use solidcraft_viewport::ViewAngles;
    for style in ["axes", "custom"] {
        let mut h = Harness::new();
        h.call("ui.prefs", json!({"navigator_style": style}));
        h.app.preferences.navigation.look_at_anim = false;
        h.settle();
        let design = h.app.session.doc.to_json();
        assert!(!h.app.preferences.show_view_angles, "off by default");
        assert!(crate::scenario::rect_of("view_angles:readout").is_none());
        // View ▸ View angles runs view.angle_readout.
        let view = crate::scenario::handle_at("nav:view").unwrap();
        h.call("ui.click", json!({"x": view.x, "y": view.y}));
        let check = crate::scenario::handle_at("view:view_angles").unwrap();
        h.call("ui.click", json!({"x": check.x, "y": check.y}));
        assert!(h.app.preferences.show_view_angles);
        h.call("ui.click", json!({"x": view.x, "y": view.y}));
        h.call("ui.view", json!({"view": "front"}));
        h.settle();
        let readout = crate::scenario::rect_of("view_angles:readout").expect("the readout shows once it is on");
        let axis = crate::scenario::rect_of("axis_view:outer").unwrap();
        assert!(
            readout.top() >= axis.bottom() && readout.right() <= axis.right() && readout.right() > axis.center().x,
            "{style}: {readout:?} under {axis:?}"
        );
        let lines = |h: &Harness| crate::view_angles::lines(&h.app);
        assert_eq!(lines(&h), ("Pitch 0.0° · Yaw 0.0° · Roll 0.0°".to_string(), "Ortho".to_string()));
        h.call("ui.view", json!({"view": "right"}));
        h.app.ui.perspective = true;
        h.settle();
        assert_eq!(lines(&h), ("Pitch 0.0° · Yaw -90.0° · Roll 0.0°".to_string(), "Persp".to_string()));
        h.call("ui.view", json!({"view": "top"}));
        h.settle();
        assert_eq!(lines(&h).0, "Pitch 90.0° · Yaw 0.0° · Roll 0.0°");
        // A click on the readout opens the card with the current angles; Apply turns the view.
        let camera = h.app.cam;
        h.call("ui.click", json!({"x": readout.center().x, "y": readout.center().y}));
        assert_eq!(h.app.cam, camera, "the click opens the card, it does not move the view");
        assert!(crate::scenario::rect_of("view_angles:card").is_some());
        let draft = h.ctx.data(|d| d.get_temp::<ViewAngles>(crate::view_angles::draft_id())).expect("the card holds the typed angles");
        assert!((draft.pitch - 90.0).abs() < 1e-3 && draft.yaw == 0.0 && draft.roll == 0.0, "{draft:?}");
        h.ctx.data_mut(|d| d.insert_temp(crate::view_angles::draft_id(), ViewAngles { yaw: 30.0, pitch: 15.0, roll: -10.0 }));
        h.frame();
        let apply = crate::scenario::handle_at("dialog:button:Apply").unwrap();
        h.call("ui.click", json!({"x": apply.x, "y": apply.y}));
        h.settle();
        let a = h.app.cam.view_angles();
        assert!((a.yaw - 30.0).abs() < 1e-9 && (a.pitch - 15.0).abs() < 1e-9 && (a.roll + 10.0).abs() < 1e-9, "{a:?}");
        assert_eq!((h.app.cam.target, h.app.cam.distance), (camera.target, camera.distance), "only the orientation changes");
        assert_eq!(lines(&h).0, "Pitch 15.0° · Yaw 30.0° · Roll -10.0°");
        // A click elsewhere closes the card; the command turns the readout off again.
        let centre = h.app.viewport.rect.unwrap().center();
        h.call("ui.click", json!({"x": centre.x, "y": centre.y}));
        assert!(crate::scenario::rect_of("view_angles:card").is_none());
        h.call("engine.execute", json!({"command": "view.angle_readout", "params": {"enabled": false}}));
        h.settle();
        assert!(!h.app.preferences.show_view_angles);
        assert!(crate::scenario::rect_of("view_angles:readout").is_none());
        assert_eq!(h.app.session.doc.to_json(), design);
        assert!(h.app.session.undo.is_empty());
    }
}

/// The card's zero buttons and per-axis locks (#4581): zero turns one angle to 0° at once, and a
/// locked angle stays put through orbit turns and Apply, so a symmetrical view can hold its yaw
/// while only the pitch is adjusted.
#[test]
fn view_angles_card_zero_buttons_and_axis_locks() {
    use solidcraft_viewport::ViewAngles;
    let mut h = Harness::new();
    h.app.preferences.navigation.look_at_anim = false;
    h.call("engine.execute", json!({"command": "view.angle_readout", "params": {"enabled": true}}));
    h.call("ui.view", json!({"view": "iso"}));
    h.settle();
    let readout = crate::scenario::rect_of("view_angles:readout").expect("the readout shows once it is on");
    h.call("ui.click", json!({"x": readout.center().x, "y": readout.center().y}));
    assert!(crate::scenario::rect_of("view_angles:card").is_some());
    // The iso view has a non-zero yaw; its zero button turns it to the front view at once.
    let before = h.app.cam.view_angles();
    assert!(before.yaw.abs() > 1.0, "{before:?}");
    let zero = crate::scenario::handle_at("view_angles:zero:yaw").expect("a zero button per axis");
    h.call("ui.click", json!({"x": zero.x, "y": zero.y}));
    h.settle();
    let after = h.app.cam.view_angles();
    assert!(after.yaw.abs() < 1e-6, "{after:?}");
    assert!((after.pitch - before.pitch).abs() < 1e-6, "only yaw zeroed: {after:?}");
    // Lock yaw: an orbit turn moves the pitch but never the locked yaw, and the locked axis's
    // zero button goes inert.
    let lock = crate::scenario::handle_at("view_angles:lock:yaw").expect("a lock per axis");
    h.call("ui.click", json!({"x": lock.x, "y": lock.y}));
    assert!(h.app.ui.view_angles_lock_yaw);
    let yaw = h.app.cam.view_angles().yaw;
    h.app.run("view.navigate", json!({"camera": h.app.cam, "action": "up", "degrees": 20.0})).unwrap();
    let turned = h.app.cam.view_angles();
    assert!((turned.yaw - yaw).abs() < 1e-6, "a locked yaw survives an orbit turn: {turned:?}");
    assert!(turned.pitch > before.pitch + 10.0, "the turn moved the pitch: {turned:?}");
    let zero = crate::scenario::handle_at("view_angles:zero:yaw").unwrap();
    h.call("ui.click", json!({"x": zero.x, "y": zero.y}));
    h.settle();
    assert!((h.app.cam.view_angles().yaw - yaw).abs() < 1e-6, "the locked axis's zero button is inert");
    // Apply keeps the locked angle whatever the card holds for it.
    h.ctx.data_mut(|d| d.insert_temp(crate::view_angles::draft_id(), ViewAngles { yaw: 40.0, pitch: 20.0, roll: 0.0 }));
    h.frame();
    let apply = crate::scenario::handle_at("dialog:button:Apply").unwrap();
    h.call("ui.click", json!({"x": apply.x, "y": apply.y}));
    h.settle();
    let applied = h.app.cam.view_angles();
    assert!((applied.yaw - yaw).abs() < 1e-6, "Apply keeps the locked yaw: {applied:?}");
    assert!((applied.pitch - 20.0).abs() < 1e-6, "{applied:?}");
    // Unlocking lets the zero button work again.
    let lock = crate::scenario::handle_at("view_angles:lock:yaw").unwrap();
    h.call("ui.click", json!({"x": lock.x, "y": lock.y}));
    assert!(!h.app.ui.view_angles_lock_yaw);
    let zero = crate::scenario::handle_at("view_angles:zero:yaw").unwrap();
    h.call("ui.click", json!({"x": zero.x, "y": zero.y}));
    h.settle();
    assert!(h.app.cam.view_angles().yaw.abs() < 1e-6);
    assert!(h.app.session.undo.is_empty(), "view angles never touch the design");
}

/// In the corner (#7893) the buttons sit as in the dialogs: right-aligned, dismissals first and the
/// main action right-most; when they wrap, the row with the main action is the bottom one.
#[test]
fn corner_toast_buttons_follow_the_dialogs_and_keep_the_main_action_bottom_right() {
    use ToastKind::{Dismiss, Primary, Secondary};
    let row_width = TOAST_WIDTH - 40.0;
    // Three short ones fit one row: Close, Don't ask again, Stand it up.
    let three = [(90.0, Primary), (110.0, Secondary), (50.0, Dismiss)];
    let spots = toast_action_spots_trailing(&three, row_width, 8.0, 28.0);
    assert!(spots.iter().all(|s| s.top() == 0.0), "one row: {spots:?}");
    assert!((spots[0].right() - row_width).abs() < 0.01, "the main action is right-most: {spots:?}");
    assert!(spots[2].right() < spots[1].left() && spots[1].right() < spots[0].left(), "dismiss, alternative, main: {spots:?}");
    // The 3D mouse offer's four wrap: the main action and its alternative below, the dismissals above.
    let four = [(90.0, Primary), (190.0, Secondary), (50.0, Dismiss), (120.0, Dismiss)];
    let spots = toast_action_spots_trailing(&four, row_width, 8.0, 28.0);
    let bottom = spots.iter().map(|s| s.top()).fold(0.0, f32::max);
    assert!(bottom > 0.0, "wrapped: {spots:?}");
    assert_eq!(spots[0].top(), bottom, "the main action is on the bottom row");
    assert!((spots[0].right() - row_width).abs() < 0.01, "and right-most");
    for (i, spot) in spots.iter().enumerate() {
        assert!(spot.left() >= -0.01 && spot.right() <= row_width + 0.01, "inside the row: {spot:?}");
        for other in &spots[i + 1..] {
            assert!(!spot.intersects(*other), "{spot:?} overlaps {other:?}");
        }
    }
    // Hostile widths never panic and give one spot per button.
    for bad in [f32::NAN, f32::INFINITY, -5.0, 0.0] {
        assert_eq!(toast_action_spots_trailing(&four, bad, 8.0, 28.0).len(), 4);
    }
}

/// In the corner every toast is `TOAST_WIDTH` wide, whatever its text, and sits against the right of
/// `free`; at the centre (the old place, a preference) each is as wide as its text, centred.
#[test]
fn corner_toasts_share_one_width_against_the_right_edge() {
    let ctx = crate::fonts::test_context();
    let free = Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 700.0));
    for place in [ToastPlace::Corner, ToastPlace::Centre] {
        place.publish(&ctx);
        let mut rects = Vec::new();
        draw(&ctx, |ui| {
            for text in ["Open done", "Calibrating your 3D mouse fixes swapped or reversed axes and sets its speed and feel."] {
                rects.push(paint_toast(ui, free, text.into(), false, false).unwrap());
            }
        });
        match place {
            ToastPlace::Corner => {
                for r in &rects {
                    assert!((r.width() - TOAST_WIDTH).abs() < 0.5, "{r:?}");
                    assert!((r.right() - free.right()).abs() < 0.5, "against the right edge: {r:?}");
                }
            }
            ToastPlace::Centre => {
                assert!(rects[0].width() < rects[1].width(), "as wide as their text: {rects:?}");
                for r in &rects {
                    assert!((r.center().x - free.center().x).abs() < 0.5, "centred: {r:?}");
                }
            }
        }
    }
    ToastPlace::Corner.publish(&ctx);
}

/// A pane at the right edge (an edge-docked dialog, the Assistant) takes the corner column's
/// width with it: the stack moves, at full `TOAST_WIDTH`, to just left of the pane instead of
/// being squeezed into the strip beside it (#8804, as the frame-rate readout does, #6755).
#[test]
fn corner_toasts_move_left_of_a_pane_at_the_right_edge_at_full_width() {
    let t = Tokens::get();
    let view = Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0));
    let axis = Rect::from_min_max(pos2(1600.0 - 8.0 - 110.0, 8.0), pos2(1592.0, 118.0));
    let alone = corner_free(view, &[axis]);
    assert!((alone.right() - (view.right() - t.space_8)).abs() < 0.01, "no pane keeps the corner: {alone:?}");
    for width in [230.0, 280.0, 480.0, 760.0] {
        let pane = Rect::from_min_max(pos2(1600.0 - 8.0 - width, 40.0), pos2(1592.0, 990.0));
        let free = corner_free(view, &[axis, pane]);
        assert!(free.width() >= TOAST_WIDTH - 0.5, "{width}: squeezed to {free:?}");
        assert!(!free.intersects(pane), "{width}: {free:?} over {pane:?}");
        assert!(free.right() <= pane.left() - t.space_8 + 0.01, "{width}: {free:?} not left of {pane:?}");
        assert!(view.contains_rect(free), "{width}: {free:?} outside the view");
    }
    // Nothing is wide enough: a tall place left of the pane beats a full-width strip a line high.
    let small = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 1000.0));
    let axis = Rect::from_min_max(pos2(1000.0 - 8.0 - 110.0, 8.0), pos2(992.0, 118.0));
    let pane = Rect::from_min_max(pos2(1000.0 - 8.0 - 760.0, 40.0), pos2(992.0, 990.0));
    let free = corner_free(small, &[axis, pane]);
    assert!(free.width() > 40.0 && free.height() >= 8.0 * t.space_8, "a strip too flat to show a toast: {free:?}");
    assert!(!free.intersects(pane), "{free:?} over {pane:?}");
    // Hostile input never panics or loops, and gives a finite rect or nothing.
    let nan = Rect::from_min_max(pos2(f32::NAN, 0.0), pos2(10.0, f32::NAN));
    let inf = Rect::from_min_max(pos2(f32::NEG_INFINITY, f32::NEG_INFINITY), pos2(f32::INFINITY, f32::INFINITY));
    let many: Vec<Rect> = (0..40).map(|i| Rect::from_min_max(pos2(i as f32 * 30.0, 0.0), pos2(i as f32 * 30.0 + 20.0, 1000.0))).collect();
    let cases: [(Rect, Vec<Rect>); 5] = [
        (view, vec![nan, inf]),
        (view, vec![view]),
        (Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0)), vec![axis]),
        (view, many),
        (Rect::NOTHING, vec![axis]),
    ];
    for (v, obstacles) in &cases {
        let free = corner_free(*v, obstacles);
        assert!(!free.is_positive() || (free.is_finite() && v.contains_rect(free)), "{free:?} in {v:?}");
    }
}

/// With a real dialog docked at the right edge, a long status toast stays `TOAST_WIDTH` wide left
/// of it, clear of everything covered, and goes back to the corner when the dialog closes (#8804).
#[test]
fn corner_toast_keeps_its_width_beside_a_docked_dialog() {
    use crate::scenario::rect_of;
    let t = Tokens::get();
    for mode in [LayoutMode::Floating, LayoutMode::Docked] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.set", json!({"layout": mode}));
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        let text = "Calibrating your 3D mouse fixes swapped or reversed axes and sets its speed and feel.";
        h.app.start("parts.insert");
        h.app.status = Some((text.into(), h.app.status_now_ms(), true));
        h.frames(3);
        let dialog = h.app.viewport.dialog_rect.expect("the dialog is open");
        let layout = h.app.viewport.layout.as_ref().unwrap();
        let content = crate::shell::content_rect(&h.app, layout.viewport);
        let toast = rect_of("toast").expect("the toast is drawn beside the dialog");
        assert!((toast.width() - TOAST_WIDTH).abs() < 0.5, "{mode:?}: {toast:?} beside {dialog:?}");
        assert!(!toast.intersects(dialog), "{mode:?}: {toast:?} over {dialog:?}");
        assert!(content.contains_rect(toast), "{mode:?}: {toast:?} outside {content:?}");
        for covered in crate::shell::covered_rects(&h.app) {
            assert!(!toast.intersects(covered), "{mode:?}: {toast:?} under {covered:?}");
        }
        h.app.dialog = None;
        h.app.status = Some((text.into(), h.app.status_now_ms(), true));
        h.frames(3);
        let layout = h.app.viewport.layout.as_ref().unwrap();
        let content = crate::shell::content_rect(&h.app, layout.viewport);
        let toast = rect_of("toast").expect("the toast is drawn");
        assert!((toast.right() - (content.right() - t.space_8)).abs() < 0.5, "{mode:?}: back in the corner: {toast:?} in {content:?}");
        assert!((toast.width() - TOAST_WIDTH).abs() < 0.5, "{mode:?}: {toast:?}");
    }
}

/// Extrude with a distance of 1e9 mm drew the taper handle's dashed line a billion millimetres
/// long into the viewport: the frame never finished and filled the memory. It now draws at once.
#[test]
fn a_huge_extrude_distance_draws_its_handles_at_once() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.settle();
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    h.step(&json!({"click": {"world": [20, 15, 20]}})).unwrap();
    let started = std::time::Instant::now();
    h.step(&json!({"text": "1e9"})).unwrap();
    h.frames(4);
    assert!(crate::scenario::handle_at("taper").is_some(), "the taper handle is drawn");
    assert!(started.elapsed().as_secs_f64() < 10.0, "{:?}", started.elapsed());
}

/// The taper handle's limits come from the profiles' inradii, a grid search over every side:
/// an open extrude works them out once for its profiles, not every frame, and again when the
/// profiles change.
#[test]
fn an_open_extrude_keeps_its_taper_limits_while_the_profiles_stay() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[-20,-20],"p1":[20,20]})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":6})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
    h.settle();
    h.step(&json!({"start":"solid.extrude"})).unwrap();
    // Keep the profile click clear of the newly opened dialog.
    h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
    h.step(&json!({"click":{"world":[15,15,0]}})).unwrap();
    h.frames(2);
    assert!(crate::scenario::handle_at("taper").is_some(), "the taper handle is drawn");
    let once = crate::canvas::taper_radii_worked_out();
    h.frames(20);
    assert_eq!(crate::canvas::taper_radii_worked_out(), once, "the same profile: not worked out again");
    h.step(&json!({"text":"25"})).unwrap();
    h.frames(4);
    assert_eq!(crate::canvas::taper_radii_worked_out(), once, "only the height changed");
    // The disc in the hole joins the extrude: other profiles, other limits.
    h.step(&json!({"click":{"world":[-3,-3,0]}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().map(|d| d.inputs[0].items.len()), Some(2), "{:?}", h.app.dialog.as_ref().map(|d| &d.inputs[0].items));
    assert!(crate::canvas::taper_radii_worked_out() > once, "new profiles are worked out");
}

fn point_overlays(app: &SolveApp) -> Vec<Shape> {
    let ctx = egui::Context::default();
    let proj = display_proj(app);
    let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(proj.rect), ..Default::default() }, |ui| {
        overlays(app, &ui.ctx().layer_painter(egui::LayerId::background()), &proj);
    });
    output.textures_delta.clear();
    output.shapes.into_iter().map(|shape| shape.shape).collect()
}

fn point_selection_rings(shapes: &[Shape]) -> Vec<Pos2> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Circle(circle)
                if circle.radius == 6.0 && circle.stroke == Stroke::new(2.0, Tokens::get().sel_edge) && circle.fill == Color32::TRANSPARENT =>
            {
                Some(circle.center)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn selected_sketch_points_stay_marked_after_hover_and_in_dialogs() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10,10],[30,10]]})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.settle();
    let plain = point_overlays(&h.app);
    assert!(point_selection_rings(&plain).is_empty());
    h.step(&json!({"click":{"sketch":[10,10]}})).unwrap();
    h.step(&json!({"click":{"sketch":[30,10]},"shift":true})).unwrap();
    h.step(&json!({"move":[5,5]})).unwrap();
    assert!(h.app.viewport.hover.is_none());
    assert_eq!(h.app.session.selection.iter().filter(|sel| matches!(sel, Sel::SketchPoint { .. })).count(), 2);
    let marked = point_overlays(&h.app);
    let proj = display_proj(&h.app);
    let expected = [Vec3::new(10.0, 10.0, 0.0), Vec3::new(30.0, 10.0, 0.0)].map(|point| proj.to_screen(point).unwrap());
    let rings = point_selection_rings(&marked);
    assert_eq!(rings.len(), 2, "selection must remain visible after hover leaves");
    assert!(expected.iter().all(|point| rings.iter().any(|ring| ring.distance(*point) < 0.01)));
    // The markers that describe the points' constraint state keep their original fill.
    let fills = |shapes: &[Shape]| {
        shapes.iter().filter_map(|shape| if let Shape::Rect(rect) = shape { Some((rect.rect, rect.fill)) } else { None }).collect::<Vec<_>>()
    };
    assert_eq!(fills(&plain), fills(&marked));
    h.app.start("sketch.mirror");
    assert!(h.app.session.selection.is_empty(), "preselection transfers to the dialog");
    assert_eq!(point_selection_rings(&point_overlays(&h.app)), rings, "dialog inputs stay highlighted");
    h.call("ui.key", json!({"key":"Escape"}));
    h.app.run("select.clear", json!({})).unwrap();
    assert!(point_selection_rings(&point_overlays(&h.app)).is_empty());
}

#[test]
fn selected_sketch_point_aliases_respect_owner_and_visibility() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10,10],[30,10]]})).unwrap();
    h.app.run("sketch.point", json!({"point":[20,20],"id":"custom:point"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.settle();
    let sid = h.app.session.active_sketch.unwrap();
    let origin = crate::open_meshing::session_world(&h.app.session).sketch(sid).unwrap().sketch.points[0].id.clone();
    let ids = [origin, "custom:point".into(), "l1.end".into(), format!("{sid}:l1.end"), format!("{}:l1.start", sid + 1)];
    h.app.run("select.set", json!({"items":ids.iter().map(|id| json!({"type":"sketch_point","id":id})).collect::<Vec<_>>()})).unwrap();
    let rings = point_selection_rings(&point_overlays(&h.app));
    let proj = display_proj(&h.app);
    let expected = [Vec3::ZERO, Vec3::new(20.0, 20.0, 0.0), Vec3::new(30.0, 10.0, 0.0)].map(|point| proj.to_screen(point).unwrap());
    assert_eq!(rings.len(), 3, "aliases deduplicate, colon-containing local IDs survive, foreign owners are ignored");
    assert!(expected.iter().all(|point| rings.iter().any(|ring| ring.distance(*point) < 0.01)));
    h.app.run("sketch.options", json!({"show_points":false})).unwrap();
    assert_eq!(
        point_selection_rings(&point_overlays(&h.app)),
        vec![expected[0]],
        "selection does not reveal hidden points; the origin stays visible"
    );
}

#[test]
fn live_analysis_status_uses_session_settings_and_declared_clear_without_history() {
    let mut h = Harness::new();
    h.app.preferences.viewport_status_details = false;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.session.mark_saved();
    let before = (h.app.session.doc.to_json(), h.app.session.undo.len());
    for (command, params, expected, key) in [
        ("inspect.zebra", json!({"stripes":14.5}), "14.5 stripes", false),
        ("inspect.zebra", json!({"stripes":14.5,"pattern":"isophote"}), "Isophotes · 14.5 stripes", false),
        ("inspect.draft", json!({"pull":[0,0,1],"angle":7.5}), "Z · 7.5°", true),
        ("inspect.environment_map", json!({}), "", false),
        ("inspect.accessibility", json!({"direction":[0,0,1]}), "from Z", true),
        ("inspect.curvature_map", json!({"radius":12}), "R 12.00 mm", true),
        ("inspect.thickness", json!({"min":2}), "≥ 2.00 mm", true),
        ("inspect.thickness", json!({"min":2,"max":5}), "2.00 mm … 5.00 mm", true),
        ("inspect.continuity", json!({"edges":[[5,0,0]],"samples":5}), "1 edges", false),
    ] {
        h.app.run(command, params).unwrap();
        let effect = h.app.session.status_items().remove(0);
        let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
        assert_eq!(item.setting, expected);
        assert_eq!(item.has_key, key);
        assert_eq!(item.name, crate::toolbar::persistent_button_name(&h.app, solidcraft_engine::find_command(command).unwrap()));
        h.frames(4);
        assert!(crate::scenario::rect_of(&format!("viewport_status:{}:item", item.id)).is_some());
        if key {
            assert!(crate::scenario::rect_of("analysis:legend").is_none());
            h.step(&json!({"click":{"handle":format!("viewport_status:{}:key",item.id)}})).unwrap();
            h.frames(3);
            let pill = crate::scenario::rect_of(&format!("viewport_status:{}:item", item.id)).unwrap();
            let card = crate::scenario::rect_of("viewport_status:card").unwrap();
            assert!(card.top() > pill.bottom());
            assert!((card.left() - pill.left()).abs() < 1.0);
            h.step(&json!({"key":"Escape"})).unwrap();
            assert!(h.app.viewport_status.open_key.is_none());
            assert_eq!(h.app.session.status_items()[0].command, command);
        }
        h.step(&json!({"click":{"handle":format!("viewport_status:{}:close",item.id)}})).unwrap();
        assert!(h.app.session.status_items().is_empty());
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), before);
        assert!(!h.app.session.is_dirty());
    }
}

#[test]
fn analysis_status_preference_restores_corner_legend_and_old_escape() {
    let mut h = Harness::new();
    h.app.run("inspect.draft", json!({})).unwrap();
    h.call("ui.prefs", json!({"viewport_analysis_status":false}));
    h.frames(4);
    assert!(crate::scenario::rect_of("analysis:legend").is_some());
    assert!(crate::scenario::rect_of("viewport_status:row").is_none());
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.session.analysis.is_some());
    assert!(h.app.preferences.persistent_ribbon_pressed);
    assert!(h.app.session.single_surface_analysis());
    h.call("ui.prefs", json!({"viewport_analysis_status":true}));
    h.frames(4);
    assert!(crate::scenario::rect_of("analysis:legend").is_none());
    assert!(crate::scenario::rect_of("viewport_status:row").is_some());
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.session.analysis.is_some(), "an idle Escape keeps the analysis by default");
    h.app.preferences.escape_closes_analyses = true;
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.session.analysis.is_none(), "the preference restores Escape closing it");
}

#[test]
fn analysis_status_formats_units_and_truthful_non_axis_directions() {
    let mut h = Harness::new();
    h.app.run("inspect.draft", json!({"pull":[1,1,0],"angle":2})).unwrap();
    let effect = h.app.session.status_items().remove(0);
    assert_eq!(crate::viewport_status::presentation(&h.app, &effect).unwrap().setting, "(0.71, 0.71, 0.00) · 2°");
    h.app.run("inspect.accessibility", json!({"direction":[0,0,-1]})).unwrap();
    let effect = h.app.session.status_items().remove(0);
    assert_eq!(crate::viewport_status::presentation(&h.app, &effect).unwrap().setting, "from −Z");
    h.app.run("inspect.curvature_map", json!({"radius":25.4})).unwrap();
    let effect = h.app.session.status_items().remove(0);
    for (units, expected) in [("mm", "R 25.40 mm"), ("in", "R 1.000 in")] {
        h.app.session.doc_mut().units = units.into();
        assert_eq!(crate::viewport_status::presentation(&h.app, &effect).unwrap().setting, expected);
    }
}

#[test]
fn analysis_status_escape_ends_live_tool_before_effect_and_never_hidden_section() {
    let mut h = Harness::new();
    h.app.preferences.viewport_section_status = false;
    h.app.preferences.escape_closes_analyses = true;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.start("inspect.continuity");
    assert!(h.app.tool.is_some());
    assert!(!h.app.session.continuity.is_empty());
    h.frames(3);
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.tool.is_none());
    assert!(!h.app.session.continuity.is_empty(), "first Escape only puts down the live tool");
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.session.continuity.is_empty());
    h.app.run("inspect.zebra", json!({})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XY"})).unwrap();
    h.app.run("inspect.draft", json!({})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XZ"})).unwrap();
    h.frames(3);
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.session.analysis.is_none());
    assert!(!h.app.session.section.is_empty(), "a later-issue effect with no presented item is ineligible");
}

#[test]
fn analysis_status_escape_yields_to_search_even_without_text_field_focus() {
    let mut h = Harness::new();
    h.app.run("inspect.draft", json!({})).unwrap();
    h.frames(3);
    let effect = h.app.session.status_items().remove(0);
    let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
    h.step(&json!({"click":{"handle":format!("viewport_status:{}:key",item.id)}})).unwrap();
    assert!(h.app.viewport_status.open_key.is_some());
    h.app.start("ui.palette");
    h.frames(3);
    h.ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(!h.app.ui.palette_open, "Search commands owns the first Escape");
    assert!(h.app.viewport_status.open_key.is_some());
    assert!(h.app.session.analysis.is_some());
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.viewport_status.open_key.is_none());
    assert!(h.app.session.analysis.is_some(), "the following Escape closes only the analysis key");
}

#[test]
fn analysis_status_ignores_invalid_layout_bounds_without_ending_the_effect() {
    let mut h = Harness::new();
    h.app.run("inspect.draft", json!({})).unwrap();
    let before = (h.app.session.status_items(), h.app.session.revision);
    for bounds in [Rect::NOTHING, Rect::from_min_max(pos2(165.0, 165.0), pos2(1.0, 1.0)), Rect::from_min_max(pos2(f32::NAN, 0.0), pos2(10.0, 10.0))] {
        crate::viewport_status::show(&mut h.app, &h.ctx, bounds);
        assert_eq!((h.app.session.status_items(), h.app.session.revision), before);
    }
}

#[test]
fn section_details_show_the_planes_name_and_its_angles_and_an_angle_turns_it() {
    use crate::ui_kit::DetailValue as V;
    let mut h = Harness::new();
    h.app.run("inspect.section", json!({"plane":"XZ","at":10,"hatch":false})).unwrap();
    let id = h.app.session.section[0].id;
    h.app.run("inspect.section.save", json!({"name": "Mid cut", "plane": id})).unwrap();
    let effect = h.app.session.status_items().into_iter().find(|e| e.command == "inspect.section").unwrap();
    let details = crate::viewport_details::description(&h.app, &effect);
    assert_eq!(details.caption.as_deref(), Some("Mid cut"));
    let ids: Vec<_> = details.settings.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["plane", "offset", "angle_x", "angle_y", "flip", "hatch"]);
    assert!(details.actions.iter().any(|(id, _)| id == "section_edit"));
    let params = crate::viewport_details::edit_params(&h.app, &effect, "angle_y", &V::Angle(30.0)).unwrap();
    h.app.run("inspect.section", params).unwrap();
    assert_eq!(h.app.session.section.len(), 1, "the plane shown turns, no new one");
    let effect = h.app.session.status_items().into_iter().find(|e| e.command == "inspect.section").unwrap();
    assert_eq!(crate::viewport_status::presentation(&h.app, &effect).unwrap().setting, "Y · 10.00 mm · 0° / 30°");
}

#[test]
fn section_status_formats_actual_geometry_in_design_units_without_flip_sign_changes() {
    let mut h = Harness::new();
    h.app.preferences.viewport_status_details = false;
    for (params, metric, imperial) in [
        (json!({"plane":"XY","at":25.4,"hatch":false}), "Z · 25.40 mm", "Z · 1.000 in"),
        (json!({"plane":"XZ","at":-25.4,"flip":true}), "Y · -25.40 mm", "Y · -1.000 in"),
        (json!({"plane":{"origin":[-25.4,8,2],"normal":[-3,0,0]},"hatch":false}), "X · -25.40 mm", "X · -1.000 in"),
        (json!({"plane":{"origin":[0,0,25.4],"normal":[1e-10,0,-2]},"hatch":false}), "Z · 25.40 mm", "Z · 1.000 in"),
        (json!({"plane":{"origin":[-12,-9,4],"normal":[3,4,0]},"hatch":false}), "Y · -14.40 mm · 0° / 36.9°", "Y · -0.5669 in · 0° / 36.9°"),
        (json!({"plane":{"origin":[-12,-9,4],"normal":[3,4,0]},"flip":true}), "Y · -14.40 mm · 0° / 36.9°", "Y · -0.5669 in · 0° / 36.9°"),
    ] {
        h.app.session.doc_mut().units = "mm".into();
        h.app.run("inspect.section", params).unwrap();
        let effect = h.app.session.status_items().into_iter().find(|e| e.command == "inspect.section").unwrap();
        for (units, expected) in [("mm", metric), ("in", imperial)] {
            h.app.session.doc_mut().units = units.into();
            let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
            assert_eq!(item.setting, expected);
            assert!(item.editable && !item.has_key);
            assert_eq!(item.name, crate::toolbar::persistent_button_name(&h.app, solidcraft_engine::find_command("inspect.section").unwrap()));
        }
    }
}

#[test]
fn section_status_and_analysis_keep_slots_clear_independently_and_filter_escape_by_preferences() {
    let mut h = Harness::new();
    h.app.run("inspect.zebra", json!({})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XY","at":4})).unwrap();
    h.app.run("inspect.draft", json!({})).unwrap();
    let before = h.app.session.status_items();
    assert_eq!(before.iter().map(|e| e.command.as_str()).collect::<Vec<_>>(), ["inspect.draft", "inspect.section"]);
    assert!(!crate::viewport_status::escape(&mut h.app, false), "by default Escape is not the row's");
    assert!(!crate::viewport_status::escape(&mut h.app, true));
    assert_eq!(h.app.session.status_items(), before);
    h.app.preferences.escape_closes_analyses = true;
    assert!(crate::viewport_status::escape(&mut h.app, false));
    assert!(h.app.session.analysis.is_none() && !h.app.session.section.is_empty());
    assert!(crate::viewport_status::escape(&mut h.app, true));
    assert!(!h.app.session.section.is_empty(), "repeat cannot cascade");
    h.app.run("inspect.zebra", json!({})).unwrap();
    h.app.run("inspect.section", json!({"plane":"YZ","at":2})).unwrap();
    h.app.preferences.viewport_section_status = false;
    assert!(crate::viewport_status::escape(&mut h.app, false));
    assert!(h.app.session.analysis.is_none() && !h.app.session.section.is_empty(), "hidden Section is ineligible");
    h.app.preferences.viewport_analysis_status = false;
    assert!(!crate::viewport_status::escape(&mut h.app, false));
    h.app.preferences.viewport_section_status = true;
    h.app.run("inspect.zebra", json!({})).unwrap();
    assert!(crate::viewport_status::escape(&mut h.app, false));
    assert!(h.app.session.analysis.is_some() && h.app.session.section.is_empty(), "Section clears while analysis HUD is disabled");
    h.app.preferences.viewport_analysis_status = true;
    h.app.run("inspect.section", json!({"plane":"XY"})).unwrap();
    h.frames(3);
    let section = h.app.session.status_items().into_iter().find(|e| e.command == "inspect.section").unwrap();
    let item = crate::viewport_status::presentation(&h.app, &section).unwrap();
    h.step(&json!({"click":{"handle":format!("viewport_status:{}:close",item.id)}})).unwrap();
    assert!(h.app.session.analysis.is_some() && h.app.session.section.is_empty());
}

#[test]
fn section_status_preserves_legacy_three_items_and_dialog_escape_ownership() {
    let mut h = Harness::new();
    h.app.preferences.viewport_status_summary = false;
    h.app.preferences.escape_closes_analyses = true;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.call("ui.prefs", json!({"single_surface_analysis":false}));
    h.app.run("inspect.zebra", json!({})).unwrap();
    h.app.run("inspect.continuity", json!({})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XY","at":3})).unwrap();
    h.frames(3);
    let effects = h.app.session.status_items();
    assert_eq!(effects.len(), 3);
    for effect in &effects {
        let item = crate::viewport_status::presentation(&h.app, effect).unwrap();
        assert!(crate::scenario::rect_of(&format!("viewport_status:{}:item", item.id)).is_some());
    }
    crate::dialogs::edit_section(&mut h.app);
    h.frames(3);
    let cut = h.app.session.section.clone();
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.section, cut);
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.session.section.is_empty());
    assert!(h.app.session.analysis.is_some() && !h.app.session.continuity.is_empty());
}

#[test]
fn idle_escape_after_section_ok_keeps_the_section_unless_the_preference_is_on() {
    for escape_closes in [false, true] {
        let mut h = Harness::new();
        h.app.preferences.escape_closes_analyses = escape_closes;
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "XY".into(), feature: None }];
        h.app.start("inspect.section");
        h.frames(3);
        assert!(h.app.dialog.is_some(), "Section Analysis opens its dialog");
        h.step(&json!({"widget":"Save"})).unwrap();
        h.frames(3);
        assert!(h.app.dialog.is_none() && h.app.tool.is_none());
        let cut = h.app.session.section.clone();
        assert!(!cut.is_empty(), "OK keeps the section on");
        h.ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        h.step(&json!({"key":"Escape"})).unwrap();
        if escape_closes {
            assert!(h.app.session.section.is_empty(), "with escape_closes_analyses an idle Escape closes the section");
        } else {
            assert_eq!(h.app.session.section, cut, "an idle Escape keeps the section view");
            h.step(&json!({"key":"Escape"})).unwrap();
            assert_eq!(h.app.session.section, cut, "a second idle Escape keeps it too");
        }
    }
}

#[test]
fn section_close_ends_actual_cut_while_an_unrelated_tool_owns_escape() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.start("inspect.continuity");
    h.app.run("inspect.section", json!({"plane":"XY","at":4})).unwrap();
    h.frames(3);
    assert!(h.app.tool.is_some());
    let effect = h.app.session.status_items().into_iter().find(|e| e.command == "inspect.section").unwrap();
    let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
    h.step(&json!({"click":{"handle":format!("viewport_status:{}:close",item.id)}})).unwrap();
    assert!(h.app.session.section.is_empty());
    assert!(h.app.tool.is_some() && !h.app.session.continuity.is_empty());
}

#[test]
fn analysis_status_preferences_take_first_escape_and_release_the_next_frame() {
    let mut h = Harness::new();
    h.app.run("inspect.zebra", json!({})).unwrap();
    h.call("ui.prefs", json!({"open":"Interface"}));
    h.ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(!h.app.prefs_window.shell.open);
    assert!(h.app.session.analysis.is_some(), "Preferences owns the first Escape even without text focus");
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.session.analysis.is_some(), "an idle Escape keeps the analysis by default");
    h.app.preferences.escape_closes_analyses = true;
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.session.analysis.is_none(), "with the preference the next idle Escape ends the effect");
}

#[test]
fn analysis_status_escape_owner_survives_egui_layout_repasses() {
    for owner in ["preferences", "command", "tool", "card", "search"] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.run("inspect.draft", json!({})).unwrap();
        match owner {
            "preferences" => {
                h.call("ui.prefs", json!({"open":"Interface"}));
            }
            "command" => {
                h.app.start("solid.fillet");
                assert!(h.app.dialog.is_some());
            }
            "tool" => {
                h.app.start("inspect.continuity");
                assert!(h.app.tool.is_some());
            }
            "search" => {
                h.app.start("ui.palette");
            }
            _ => {
                h.frames(3);
                let effect = h.app.session.status_items().remove(0);
                let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
                h.step(&json!({"click":{"handle":format!("viewport_status:{}:key", item.id)}})).unwrap();
                assert!(h.app.viewport_status.open_key.is_some());
            }
        }
        h.frames(3);
        h.ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        let before = h.app.session.status_items();
        let mut passes = 0;
        // One tap, like ui.key, rather than a held Escape that makes the next press a repeat.
        let mut escape = crate::test_support::key(egui::Key::Escape);
        escape.push(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: Default::default() });
        let mut output = h.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(h.ctx.content_rect()),
                time: Some(h.ctx.input(|input| input.time) + 1.0 / 60.0),
                focused: true,
                events: escape,
                ..Default::default()
            },
            |ui| {
                passes += 1;
                h.app.logic(ui.ctx());
                h.app.ui(ui);
                if ui.ctx().current_pass_index() == 0 {
                    ui.ctx().request_discard("check Escape ownership over layout passes");
                }
            },
        );
        output.textures_delta.clear();
        assert!(passes >= 2, "the frame must actually repeat its layout");
        assert_eq!(h.app.session.status_items(), before, "{owner} owns one Escape over every pass");
        assert!(!h.app.prefs_window.shell.open && h.app.dialog.is_none() && h.app.tool.is_none() && !h.app.ui.palette_open);
        assert!(h.app.viewport_status.open_key.is_none());
        h.frame();
        h.step(&json!({"key":"Escape"})).unwrap();
        assert_eq!(h.app.session.status_items(), before, "an idle Escape after {owner} keeps the analysis by default");
        h.app.preferences.escape_closes_analyses = true;
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.session.status_items().is_empty(), "{owner} releases the following idle Escape");
    }
}

#[test]
fn analysis_status_row_and_key_stay_below_preferences_and_cannot_steal_its_click() {
    for window_first in [false, true] {
        let mut h = Harness::new();
        h.app.preferences.viewport_status_details = false;
        if window_first {
            h.call("ui.prefs", json!({"open":"Interface"}));
        }
        h.app.run("inspect.draft", json!({})).unwrap();
        h.frames(3);
        let effect = h.app.session.status_items().remove(0);
        let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
        if !window_first {
            h.step(&json!({"click":{"handle":format!("viewport_status:{}:key", item.id)}})).unwrap();
            h.call("ui.prefs", json!({"open":"Interface"}));
        }
        h.frames(3);
        let window = crate::scenario::rect_of("prefs:window").unwrap();
        let mut targets = vec![format!("viewport_status:{}:close", item.id)];
        if !window_first {
            targets.push("viewport_status:card".into());
        }
        for target in targets {
            let at = crate::scenario::rect_of(&target).unwrap().center();
            assert!(window.contains(at), "the real Preferences window must overlap {target}");
            let layer = h.ctx.layer_id_at(at).unwrap();
            assert_eq!(layer.order, egui::Order::Middle, "Preferences stays above {target}");
            assert_ne!(layer.id, egui::Id::unique("viewport_status_row"));
            assert_ne!(layer.id, egui::Id::unique("viewport_status_key"));
        }
        let at = crate::scenario::handle_at(&format!("viewport_status:{}:close", item.id)).unwrap();
        h.call("ui.click", json!({"x":at.x,"y":at.y}));
        assert!(h.app.prefs_window.shell.open);
        assert!(h.app.session.analysis.is_some(), "an occluded HUD close never receives the window's click");
    }
}

#[test]
fn analysis_status_focused_dialog_and_real_text_popup_preserve_owner_priority_in_both_policies() {
    for enabled in [false, true] {
        for popup in [false, true] {
            let mut h = Harness::new();
            h.app.preferences.viewport_section_status = false;
            h.call("ui.prefs", json!({"viewport_analysis_status":enabled}));
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            h.app.run("inspect.draft", json!({})).unwrap();
            h.app.start("solid.fillet");
            h.frames(3);
            let at = crate::scenario::handle_at("dialog:Radius").unwrap();
            h.call("ui.click", json!({"x":at.x,"y":at.y}));
            assert!(h.ctx.memory(|memory| memory.focused().is_some()), "the real radius editor has focus");
            if popup {
                h.call("ui.click", json!({"x":at.x,"y":at.y,"button":"right"}));
                assert!(any_popup_open(&h.ctx), "a real editor context menu is open");
                let mut reached_guard = false;
                let mut tap = crate::test_support::key(egui::Key::Escape);
                tap.push(egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: Default::default(),
                });
                let _output = h.ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(h.ctx.content_rect()),
                        time: Some(h.ctx.input(|input| input.time) + 1.0 / 60.0),
                        focused: true,
                        events: tap,
                        ..Default::default()
                    },
                    |ui| {
                        let first = ui.ctx().current_pass_index() == 0;
                        if first {
                            assert!(any_popup_open(ui.ctx()), "the surviving popup predicate reaches the global guard");
                            reached_guard = true;
                        }
                        h.app.logic(ui.ctx());
                        if first {
                            assert!(h.app.dialog.is_some());
                            assert!(!h.app.esc_handled, "routing first refusal is not completed cancellation");
                            assert!(ui.ctx().input(|input| input.key_pressed(egui::Key::Escape)), "the real popup still receives its Escape");
                        }
                        h.app.ui(ui);
                    },
                );
                assert!(reached_guard);
                assert!(!any_popup_open(&h.ctx));
                assert!(h.app.dialog.is_some(), "the first Escape closes only the editor's menu");
                assert!(h.app.session.analysis.is_some());
            }
            // Plain TextEdit may blur at begin-pass: this asserts behavior, not guard capture.
            h.step(&json!({"key":"Escape"})).unwrap();
            assert!(h.app.dialog.is_none(), "the dialog's own Escape still cancels in policy {enabled}");
            assert!(h.app.session.analysis.is_some());
            h.step(&json!({"key":"Escape"})).unwrap();
            assert!(h.app.session.analysis.is_some(), "an idle Escape keeps the analysis by default in policy {enabled}");
            h.app.preferences.escape_closes_analyses = true;
            h.step(&json!({"key":"Escape"})).unwrap();
            assert_eq!(h.app.session.analysis.is_none(), enabled, "with the preference the idle Escape follows the selected policy");
        }
    }
}

fn analysis_escape_relayout_frame(h: &mut Harness, mut first_pass: impl FnMut(&crate::SolveApp)) {
    let ctx = h.ctx.clone();
    let mut tap = crate::test_support::key(egui::Key::Escape);
    tap.push(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: Default::default() });
    let mut passes = 0;
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(ctx.content_rect()),
            time: Some(ctx.input(|input| input.time) + 1.0 / 60.0),
            focused: true,
            events: tap,
            ..Default::default()
        },
        |ui| {
            passes += 1;
            h.app.logic(ui.ctx());
            h.app.ui(ui);
            if ui.ctx().current_pass_index() == 0 {
                first_pass(&h.app);
                ui.ctx().request_discard("check restored policy during the same Escape frame");
            }
        },
    );
    output.textures_delta.clear();
    assert!(passes >= 2, "the policy transition must actually cross a layout re-pass");
}

#[test]
fn analysis_status_preferences_cancel_can_restore_either_policy_without_reusing_escape() {
    for saved in [false, true] {
        let mut h = Harness::new();
        h.app.preferences.viewport_section_status = false;
        h.call("ui.prefs", json!({"viewport_analysis_status":saved}));
        h.app.run("inspect.zebra", json!({})).unwrap();
        h.call("ui.prefs", json!({"open":"Interface"}));
        h.call("ui.prefs", json!({"viewport_analysis_status":!saved}));
        analysis_escape_relayout_frame(&mut h, |app| {
            assert!(!app.prefs_window.shell.open);
            assert_eq!(app.preferences.viewport_analysis_status, saved, "Cancel restores policy in pass one");
            assert!(app.session.analysis.is_some());
        });
        assert_eq!(h.app.preferences.viewport_analysis_status, saved);
        assert!(h.app.session.analysis.is_some(), "Cancel owns this Escape through pass two while restoring policy {saved}");
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.session.analysis.is_some(), "an idle Escape keeps the analysis by default");
        h.app.preferences.escape_closes_analyses = true;
        h.step(&json!({"key":"Escape"})).unwrap();
        assert_eq!(h.app.session.analysis.is_none(), saved);
    }
}

#[test]
fn analysis_status_preferences_restore_false_keeps_underlying_dialog_through_the_owned_frame() {
    let mut h = Harness::new();
    h.app.preferences.viewport_section_status = false;
    h.call("ui.prefs", json!({"viewport_analysis_status":false}));
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("inspect.draft", json!({})).unwrap();
    h.app.start("solid.fillet");
    assert!(h.app.dialog.is_some());
    h.call("ui.prefs", json!({"open":"Interface"}));
    h.call("ui.prefs", json!({"viewport_analysis_status":true}));
    analysis_escape_relayout_frame(&mut h, |app| {
        assert!(!app.prefs_window.shell.open);
        assert!(!app.preferences.viewport_analysis_status, "Cancel restores false before pass two");
        assert!(app.dialog.is_some(), "Preferences shields the existing command dialog in pass one");
    });
    assert!(h.app.dialog.is_some(), "the same Escape must not cancel the underlying dialog in pass two");
    assert!(h.app.session.analysis.is_some());
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.dialog.is_none(), "the next physical Escape belongs to the command dialog");
    assert!(h.app.session.analysis.is_some());
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.session.analysis.is_some(), "the restored legacy policy keeps shading on idle Escape");
}

/// The countdown ring around a toast's × (#7971) is the share of its time left: whole when it
/// starts, half at half time, gone when it is over, and whole for times no clock gives.
#[test]
fn the_countdown_ring_follows_the_time_left() {
    assert_eq!(countdown_left(10.0, 10.0, 6.0), 1.0);
    assert!((countdown_left(10.0, 13.0, 6.0) - 0.5).abs() < 1e-6);
    assert!((countdown_left(0.0, 1.5, 6.0) - 0.75).abs() < 1e-6);
    assert_eq!(countdown_left(10.0, 16.0, 6.0), 0.0);
    assert_eq!(countdown_left(10.0, 99.0, 6.0), 0.0);
    assert_eq!(countdown_left(10.0, 5.0, 6.0), 1.0, "a start in the future");
    for (since, now, lifetime) in [(f64::NAN, 1.0, 6.0), (0.0, f64::INFINITY, f64::INFINITY), (0.0, 1.0, 0.0), (0.0, 0.0, 0.0)] {
        let left = countdown_left(since, now, lifetime);
        assert!((0.0..=1.0).contains(&left), "{since} {now} {lifetime}: {left}");
    }
    // The arc: from twelve o'clock, clockwise (y down), over that share of a turn, on the ring.
    let centre = pos2(100.0, 50.0);
    for left in [1.0_f32, 0.75, 0.5, 0.25, 0.01] {
        let arc = countdown_arc(centre, 10.0, left);
        assert!(arc.len() >= 2, "{left}");
        assert!(arc.iter().all(|p| ((*p - centre).length() - 10.0).abs() < 1e-3), "{left}: on the ring");
        assert!((arc[0] - pos2(100.0, 40.0)).length() < 1e-3, "starts at twelve o'clock");
        assert!((swept(&arc, centre) - left).abs() < 1e-3, "{left}: sweeps {}", swept(&arc, centre));
    }
    assert!((countdown_arc(centre, 10.0, 0.25).last().copied().unwrap() - pos2(110.0, 50.0)).length() < 1e-3, "a quarter ends at three o'clock");
    for bad in [0.0_f32, -1.0, f32::NAN] {
        assert!(countdown_arc(centre, 10.0, bad).is_empty(), "{bad}");
    }
    assert!(countdown_arc(centre, f32::NAN, 0.5).is_empty() && countdown_arc(centre, 0.0, 0.5).is_empty());
}

/// The share of a turn an arc of `points` sweeps clockwise (y down) round `centre`.
fn swept(points: &[Pos2], centre: Pos2) -> f32 {
    let turn = std::f32::consts::TAU;
    points.windows(2).map(|w| ((w[1] - centre).angle() - (w[0] - centre).angle()).rem_euclid(turn)).sum::<f32>() / turn
}

#[test]
fn window_tool_hint_clears_both_tiles_navigation_rows_regardless_of_the_last_tile() {
    let mut app = SolveApp::new(Default::default(), Default::default());
    app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    // A line first: starting a tool finishes the open sketch (#19654), which deletes an empty one.
    app.run("sketch.line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
    app.start("sketch.line");
    assert_eq!(app.tool.as_ref().unwrap().cmd, "sketch.line");
    app.preferences.navigation_bar.edge = crate::ui_kit::NavigationEdge::Bottom;
    let t = Tokens::get();
    let height = crate::ui_kit::NavigationMetrics::for_size(app.preferences.navigation_bar.size).height();
    let ctx = crate::fonts::test_context();
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0));
    for place in [ToastPlace::Corner, ToastPlace::Centre] {
        place.publish(&ctx);
        let mut previous = None;
        for last_right in [false, true] {
            let mut host = Rect::NOTHING;
            let mut rows = [Rect::NOTHING; 2];
            let mut shown = Vec::new();
            // Handled output: egui panics when a frame's texture deltas are dropped unapplied.
            let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
                host = ui.max_rect();
                let navigation_top = host.bottom() - t.space_8 - crate::ui_kit::NAV_BOTTOM - height;
                rows = [
                    Rect::from_min_size(pos2(host.left() + t.space_8, navigation_top), vec2(300.0, height)),
                    Rect::from_min_size(pos2(host.right() - 300.0 - t.space_8, navigation_top), vec2(300.0, height)),
                ];
                let tile = Rect::from_min_max(
                    pos2(if last_right { host.center().x } else { host.left() }, host.top()),
                    pos2(if last_right { host.right() } else { host.center().x }, host.bottom()),
                );
                app.viewport.window = Some(host);
                app.viewport.rect = Some(tile);
                app.shell.content = Some(host);
                app.viewport.layout = Some(crate::viewport_layout::Layout {
                    viewport: tile,
                    drawable: tile,
                    middle: tile,
                    content: tile,
                    axis_view: Rect::NOTHING,
                    navigation: rows[usize::from(last_right)],
                    confirm: Rect::NOTHING,
                    usable: None,
                    panel_obstacles: None,
                });
                shown = transient_messages(&mut app, ui, host, None);
            });
            output.textures_delta.clear();
            assert_eq!(shown.len(), 1, "one actual Line instruction toast belongs to the window");
            let hint = shown[0];
            assert!(host.contains_rect(hint));
            for row in rows {
                assert!(!hint.intersects(row), "the Line hint cannot cover either tile's navigation: {hint:?}, {row:?}");
                assert!(hint.bottom() + t.space_8 <= row.top() + 0.5, "the hint leaves the shared navigation gap");
            }
            if let Some(previous) = previous {
                assert_eq!(hint, previous, "the last painted tile cannot move a window hint");
            }
            previous = Some(hint);
        }
    }
}

/// The status toast has a close (×) at its top right and no Close button (#7971): the × closes it
/// without opening the run's messages (a click elsewhere on it still does), its ring shows the
/// share of its six seconds left, and behind an issue report the × does nothing.
#[test]
fn the_status_toast_closes_with_its_x_and_shows_its_time_left() {
    let t = Tokens::get();
    let mut h = Harness::new();
    h.app.home.open = false;
    // Half its time gone.
    h.app.status = Some(("Opened".into(), h.app.status_now_ms() - STATUS_TOAST_MS / 2.0, false));
    h.frames(2);
    let toast = crate::scenario::rect_of("toast").expect("the status toast");
    let close = crate::scenario::handle_at("toast:status:close").expect("its ×");
    assert!(toast.contains(close) && close.x > toast.center().x && close.y <= toast.center().y + 1.0, "top right: {close:?} in {toast:?}");
    fn ring(shape: &Shape, ink: Color32) -> Option<Vec<Pos2>> {
        match shape {
            Shape::Path(p) if !p.closed && p.stroke.color == egui::epaint::ColorMode::Solid(ink) && p.points.len() >= 2 => Some(p.points.clone()),
            Shape::Vec(shapes) => shapes.iter().find_map(|s| ring(s, ink)),
            _ => None,
        }
    }
    let arc = h.shapes.iter().find_map(|s| ring(&s.shape, t.text_dim)).expect("the ring is drawn");
    assert!((swept(&arc, close) - 0.5).abs() < 0.05, "about half a turn left: {}", swept(&arc, close));
    assert!(h.widget("Close").is_some(), "the × has an accessible name");
    // Behind an issue report it does nothing.
    crate::ui_kit::set_input_blocked(true);
    h.step(&json!({"click": {"handle": "toast:status:close"}})).unwrap();
    h.frames(2);
    crate::ui_kit::set_input_blocked(false);
    assert!(h.app.status.is_some(), "not closed behind a report");
    h.step(&json!({"click": {"handle": "toast:status:close"}})).unwrap();
    h.frames(2);
    assert!(h.app.status.is_none(), "closed");
    assert!(!h.app.messages.open, "the × doesn't open the messages");
    assert!(crate::scenario::rect_of("toast").is_none());
    // A click elsewhere on it still opens them.
    h.app.status = Some(("Opened".into(), h.app.status_now_ms(), false));
    h.frames(2);
    h.step(&json!({"click": {"handle": "status:chip"}})).unwrap();
    h.frames(2);
    assert!(h.app.messages.open, "the card opens the messages");
}

/// The scenario harness ages the status message on its own clock, a frame each 1/60 s: on a machine
/// so loaded that more than the toast's six seconds of wall time go by between a step's frames,
/// the message the step posted is still there when the next step checks it, and it still goes
/// after six seconds of harness frames. Under load, `move_disabled_in_sketch` and
/// `print_face_ctrl_b` read no status at all.
#[test]
fn the_harness_ages_the_status_on_its_own_clock_not_the_wall_clock() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":20,"width":10,"height":5})).unwrap();
    h.settle();
    // Posted during a frame: Ctrl+B with no face selected says what to select.
    h.step(&json!({"key":"B","ctrl":true})).unwrap();
    let posted = h.app.status.clone().expect("Ctrl+B says what to select");
    crate::test_support::skip_wall_clock(STATUS_TOAST_MS + 1000.0);
    h.frames(2);
    assert_eq!(h.app.status.as_ref().map(|s| &s.0), Some(&posted.0), "a stalled wall clock took the message away");
    assert!(crate::scenario::rect_of("toast").is_some(), "the toast still shows it");
    // Posted between frames (as a control request does), then a frame shows it.
    h.app.set_status("Between frames", false);
    h.frame();
    crate::test_support::skip_wall_clock(STATUS_TOAST_MS + 1000.0);
    h.frames(2);
    assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some("Between frames"));
    // The same six seconds on the harness clock: 360 frames.
    h.frames(300);
    assert!(h.app.status.is_some(), "gone before six seconds of frames");
    h.frames(70);
    assert!(h.app.status.is_none(), "still there after six seconds of frames: {:?}", h.app.status);
    assert!(crate::scenario::rect_of("toast").is_none());
}

/// The same stall before the message's first frame: a
/// message posted between frames, then more than six seconds of wall time before the next frame,
/// is still there after that one frame.
#[test]
fn a_status_posted_between_frames_outlives_a_stall_before_its_first_frame() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.settle();
    h.app.set_status("Between frames", false);
    crate::test_support::skip_wall_clock(STATUS_TOAST_MS + 1000.0);
    h.frame();
    assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some("Between frames"));
}

/// The same stall in the middle of a frame: more than six
/// seconds of wall time going by inside one frame, before the toast decides whether its message
/// is due to go, does not take the message away.
#[test]
fn a_status_outlives_a_stall_in_the_middle_of_a_frame() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.settle();
    h.app.set_status("Seen once", false);
    h.frame();
    assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some("Seen once"));
    let once = std::sync::Once::new();
    h.ctx.on_begin_pass(
        "stall",
        std::sync::Arc::new(move |_| {
            once.call_once(|| crate::test_support::skip_wall_clock(STATUS_TOAST_MS + 1000.0));
        }),
    );
    h.frame();
    assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some("Seen once"));
}

#[test]
fn section_only_status_modal_owners_take_first_escape_across_real_layout_repasses() {
    for owner in ["preferences", "command", "tool", "search"] {
        let mut h = Harness::new();
        h.call("ui.prefs", json!({"viewport_analysis_status":false,"viewport_section_status":true,"escape_closes_analyses":true}));
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.run("inspect.section", json!({"plane":"XY","at":4})).unwrap();
        match owner {
            "preferences" => {
                h.call("ui.prefs", json!({"open":"Interface"}));
            }
            "command" => h.app.start("solid.fillet"),
            "tool" => h.app.start("inspect.continuity"),
            _ => h.app.start("ui.palette"),
        }
        h.frames(3);
        h.ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        let cut = h.app.session.section.clone();
        analysis_escape_relayout_frame(&mut h, |app| {
            assert_eq!(app.session.section, cut, "{owner} owns the tap in pass one");
            assert!(!app.prefs_window.shell.open && app.dialog.is_none() && app.tool.is_none() && !app.ui.palette_open);
        });
        assert_eq!(h.app.session.section, cut, "{owner} keeps the cut through the discarded frame");
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.session.section.is_empty(), "a distinct idle tap clears Section after {owner}");
    }
}

#[test]
fn section_only_status_real_editor_popup_then_dialog_own_escape_before_the_cut() {
    let mut h = Harness::new();
    h.call("ui.prefs", json!({"viewport_analysis_status":false,"viewport_section_status":true,"escape_closes_analyses":true}));
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XY","at":4})).unwrap();
    h.app.start("solid.fillet");
    h.frames(3);
    let at = crate::scenario::handle_at("dialog:Radius").unwrap();
    h.call("ui.click", json!({"x":at.x,"y":at.y}));
    assert!(h.ctx.memory(|memory| memory.focused().is_some()));
    h.call("ui.click", json!({"x":at.x,"y":at.y,"button":"right"}));
    assert!(any_popup_open(&h.ctx));
    let cut = h.app.session.section.clone();
    analysis_escape_relayout_frame(&mut h, |app| {
        assert!(app.dialog.is_some(), "the real popup has first refusal before Dialog cancellation");
        assert_eq!(app.session.section, cut);
    });
    assert!(!any_popup_open(&h.ctx));
    assert!(h.app.dialog.is_some());
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.section, cut, "the distinct second tap belongs to the command dialog");
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.session.section.is_empty());
}

#[test]
fn section_and_analysis_key_release_distinct_idle_escape_to_the_newest_cut() {
    let mut h = Harness::new();
    h.app.preferences.escape_closes_analyses = true;
    h.app.run("inspect.draft", json!({})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XY","at":4})).unwrap();
    h.frames(3);
    let effect = h.app.session.status_items().into_iter().find(|effect| effect.has_key).unwrap();
    let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
    h.step(&json!({"click":{"handle":format!("viewport_status:{}:key",item.id)}})).unwrap();
    assert!(h.app.viewport_status.open_key.is_some());
    let cut = h.app.session.section.clone();
    analysis_escape_relayout_frame(&mut h, |app| {
        assert!(app.viewport_status.open_key.is_none());
        assert_eq!(app.session.section, cut, "a coexisting analysis key owns the first tap");
    });
    assert!(h.app.session.analysis.is_some());
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.session.section.is_empty() && h.app.session.analysis.is_some());
}

#[test]
fn section_only_preferences_cancel_restores_either_policy_and_shields_existing_dialog() {
    for saved in [false, true] {
        let mut h = Harness::new();
        h.call("ui.prefs", json!({"viewport_analysis_status":false,"viewport_section_status":saved,"escape_closes_analyses":true}));
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.run("inspect.section", json!({"plane":"XY","at":4})).unwrap();
        if !saved {
            h.app.start("solid.fillet");
        }
        h.call("ui.prefs", json!({"open":"Interface"}));
        h.call("ui.prefs", json!({"viewport_section_status":!saved}));
        let cut = h.app.session.section.clone();
        analysis_escape_relayout_frame(&mut h, |app| {
            assert!(!app.prefs_window.shell.open);
            assert_eq!(app.preferences.viewport_section_status, saved);
            assert!(!app.preferences.viewport_analysis_status);
            assert_eq!(app.dialog.is_some(), !saved, "enabled routing protects the existing form in pass one");
            assert_eq!(app.session.section, cut);
        });
        assert_eq!(h.app.dialog.is_some(), !saved, "no tap is reinserted during the actual second pass");
        if !saved {
            h.step(&json!({"key":"Escape"})).unwrap();
            assert!(h.app.dialog.is_none());
            assert_eq!(h.app.session.section, cut);
        }
        h.step(&json!({"key":"Escape"})).unwrap();
        assert_eq!(h.app.session.section.is_empty(), saved, "both-false restores the actual legacy idle policy");
    }
}

#[test]
fn section_only_status_stays_below_preferences_for_paint_and_hit_testing() {
    let mut h = Harness::new();
    h.call("ui.prefs", json!({"viewport_analysis_status":false,"viewport_section_status":true}));
    h.app.run("inspect.section", json!({"plane":"XY","at":4})).unwrap();
    h.frames(3);
    h.call("ui.prefs", json!({"open":"Interface"}));
    h.frames(3);
    let effect = h.app.session.status_items().into_iter().find(|e| e.command == "inspect.section").unwrap();
    let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
    let at = crate::scenario::handle_at(&format!("viewport_status:{}:close", item.id)).unwrap();
    assert!(crate::scenario::rect_of("prefs:window").unwrap().contains(at));
    assert_eq!(h.ctx.layer_id_at(at).unwrap().order, egui::Order::Middle);
    h.call("ui.click", json!({"x":at.x,"y":at.y}));
    assert!(h.app.prefs_window.shell.open && !h.app.session.section.is_empty());
}

// Summary fixtures below exercise component kinds unavailable from current production producers.
#[test]
fn summary_component_uses_supplied_newest_and_aggregate_attention_at_three_and_four() {
    use crate::ui_kit::{StatusItem, StatusKind, StatusPresentation, viewport_status_summary};
    for count in [3, 4, 12] {
        for newest_kind in [StatusKind::Mode, StatusKind::Result, StatusKind::Attention] {
            for warning in [false, true] {
                let ctx = crate::fonts::test_context();
                let mut state = StatusPresentation::default();
                let items: Vec<_> = (0..count)
                    .map(|i| StatusItem {
                        id: format!("summary_{i}"),
                        kind: if i == 0 {
                            newest_kind
                        } else if warning && i == 1 {
                            StatusKind::Attention
                        } else {
                            StatusKind::Mode
                        },
                        name: format!("Source {i}"),
                        setting: format!("{i} mm"),
                        has_key: false,
                        editable: false,
                        clear_key: None,
                    })
                    .collect();
                for width in [320.0, 1600.0] {
                    let free = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 600.0));
                    // Measure settled native Area content, after its sizing/fade frames.
                    // Production animation and every exact paint assertion remain unchanged.
                    let settle_frames = (ctx.global_style().animation_time * 60.0).ceil() as usize + 2;
                    for _ in 0..settle_frames {
                        let mut warm = ctx.run_ui(egui::RawInput { screen_rect: Some(free), ..Default::default() }, |_| {
                            viewport_status_summary(&ctx, free, &items, "summary_0", &mut state, |_, _| {});
                        });
                        warm.textures_delta.clear();
                    }
                    let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(free), ..Default::default() }, |_| {
                        viewport_status_summary(&ctx, free, &items, "summary_0", &mut state, |_, _| {});
                    });
                    let mut name = false;
                    let mut more = false;
                    let mut dot = false;
                    let t = Tokens::get();
                    for shape in &output.shapes {
                        crate::test_support::each_shape(&shape.shape, &mut |shape| match shape {
                            Shape::Text(text) if text.galley.job.text == "Source 0" => name = true,
                            Shape::Text(text) if text.galley.job.text == format!("+{}", count - 1) => more = true,
                            Shape::Circle(circle) if circle.fill == t.warning && circle.radius == t.space_3 => dot = true,
                            _ => {}
                        });
                    }
                    output.textures_delta.clear();
                    assert!(name && more, "supplied newest is the first slot at every width");
                    assert_eq!(dot, warning || newest_kind == StatusKind::Attention);
                }
            }
        }
    }
}

fn summary_three_effects() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.call("ui.prefs", json!({"single_surface_analysis":false}));
    h.app.run("inspect.zebra", json!({})).unwrap();
    h.app.run("inspect.continuity", json!({})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XY","at":3})).unwrap();
    assert_eq!(h.app.session.status_items().len(), 3);
    h.frames(4);
    h
}

#[test]
fn summary_count_switch_is_independent_of_width_and_legacy_preference_keeps_effects() {
    let mut h = summary_three_effects();
    for summary in [true, false] {
        h.call("ui.prefs", json!({"viewport_status_summary":summary}));
        for width in [640, 1600] {
            h.call("ui.resize", json!({"width":width,"height":900}));
            h.frames(4);
            assert_eq!(crate::scenario::rect_of("viewport_status:summary").is_some(), summary);
            for effect in h.app.session.status_items() {
                let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
                assert_eq!(crate::scenario::rect_of(&format!("viewport_status:{}:item", item.id)).is_some(), !summary);
            }
        }
    }
    h.app.run("inspect.continuity", json!({"clear":true})).unwrap();
    h.call("ui.prefs", json!({"viewport_status_summary":true}));
    for width in [640, 1600] {
        h.call("ui.resize", json!({"width":width,"height":900}));
        h.frames(4);
        assert!(crate::scenario::rect_of("viewport_status:summary").is_none());
        assert_eq!(h.app.session.status_items().len(), 2);
    }
}

#[test]
fn summary_native_menu_escape_is_close_only_then_newest_replacement_clears_and_unfolds() {
    let mut h = summary_three_effects();
    h.app.preferences.escape_closes_analyses = true;
    let oldest = h.app.session.status_items().first().unwrap().id;
    h.app.run("inspect.draft", json!({})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.status_items().first().unwrap().id, oldest);
    let latest = h.app.session.newest_status_item(&[solidcraft_engine::status_items::StatusId::SurfaceAnalysis]).unwrap();
    let item = crate::viewport_status::presentation(&h.app, &latest).unwrap();
    assert!(crate::scenario::rect_of(&format!("viewport_status:{}:summary", item.id)).is_some());
    h.step(&json!({"click":{"handle":"viewport_status:summary"}})).unwrap();
    h.frames(3);
    assert!(any_popup_open(&h.ctx));
    assert!(crate::scenario::rect_of("menu:viewport_status_clear_all").is_some());
    let mut previous = f32::NEG_INFINITY;
    for effect in h.app.session.status_items() {
        let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
        let row = crate::scenario::rect_of(&format!("viewport_status:{}:item", item.id)).unwrap();
        assert!(row.top() > previous, "menu order follows oldest slots rather than newest activation");
        previous = row.top();
    }
    analysis_escape_relayout_frame(&mut h, |app| {
        assert_eq!(app.session.status_items().len(), 3, "footer Esc hint is not a clear-all binding");
    });
    assert!(!any_popup_open(&h.ctx));
    assert_eq!(h.app.session.status_items().len(), 3);
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(3);
    assert!(h.app.session.analysis.is_none());
    assert!(!h.app.session.section.is_empty() && !h.app.session.continuity.is_empty());
    assert!(crate::scenario::rect_of("viewport_status:summary").is_none());
}

#[test]
fn summary_menu_yields_to_preferences_and_command_dialog_without_resuming_or_stealing_focus() {
    use solidcraft_engine::status_items::StatusId;
    fn contains_text(shape: &Shape, text: &str) -> bool {
        match shape {
            Shape::Text(shape) => shape.galley.text() == text,
            Shape::Vec(shapes) => shapes.iter().any(|shape| contains_text(shape, text)),
            _ => false,
        }
    }
    for owner in ["preferences", "command", "stacked"] {
        let mut h = summary_three_effects();
        let frames = (h.ctx.global_style().animation_time * 60.0).ceil() as usize + 2;
        h.step(&json!({"click":{"handle":"viewport_status:summary"}})).unwrap();
        h.frames(frames);
        assert!(any_popup_open(&h.ctx));
        assert!(crate::scenario::rect_of("menu:viewport_status_clear_all").is_some());
        let effects = h.app.session.status_items();
        let eligible = [StatusId::SurfaceAnalysis, StatusId::Continuity, StatusId::Section];
        let newest = h.app.session.newest_status_item(&eligible);
        let document = serde_json::to_value(&*h.app.session.doc).unwrap();
        if owner != "preferences" {
            h.app.start("solid.fillet");
            assert!(h.app.dialog.is_some());
        }
        if owner != "command" {
            h.call("ui.prefs", json!({"open":"Interface"}));
        }
        h.frames(frames);
        assert!(!any_popup_open(&h.ctx), "{owner} dismisses the lower Summary popup");
        assert!(crate::scenario::rect_of("menu:viewport_status_clear_all").is_none());
        let heading = solidcraft_ui_text::tr_by_id("ui.viewport_status_summary_heading").to_uppercase();
        assert!(!h.shapes.iter().any(|shape| contains_text(&shape.shape, &heading)), "no Summary list paints over {owner}");
        if owner != "command" {
            h.step(&json!({"click":{"handle":"prefs:search"}})).unwrap();
            let focus = h.ctx.memory(|memory| memory.focused()).expect("native click focuses Preferences search");
            h.frames(frames);
            assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(focus), "Summary must not reclaim focus");
            assert!(!h.app.viewport_status.owns_focus(&h.ctx));
        }
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(!h.app.prefs_window.shell.open);
        assert_eq!(h.app.dialog.is_some(), owner == "stacked", "one Escape closes only the highest owner");
        assert_eq!(h.app.session.status_items(), effects);
        assert_eq!(h.app.session.newest_status_item(&eligible), newest);
        assert_eq!(serde_json::to_value(&*h.app.session.doc).unwrap(), document);
        assert!(!any_popup_open(&h.ctx), "a dismissed Summary must not reopen after the owner closes");
        if owner == "stacked" {
            h.step(&json!({"key":"Escape"})).unwrap();
            assert!(h.app.dialog.is_none());
            assert_eq!(h.app.session.status_items(), effects);
        }
        h.step(&json!({"click":{"handle":"viewport_status:summary"}})).unwrap();
        h.frames(frames);
        assert!(any_popup_open(&h.ctx), "a distinct native click can reopen Summary");
        assert_eq!(h.app.session.status_items(), effects);
    }
}

#[test]
fn section_popup_opened_beside_a_command_dialog_edits_live_and_keeps_the_dialog() {
    use crate::ui_kit::{DetailEvent, DetailValue as V};
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"corner":[0,0,0],"length":20,"width":20,"height":20,"body_name":"Block"})).unwrap();
    h.app.run("solid.box", json!({"corner":[10,10,10],"length":20,"width":20,"height":20,"body_name":"Cutter"})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XY","at":3})).unwrap();
    h.app.session.selection.clear();
    h.app.start("solid.combine");
    h.frames(4);
    h.step(&json!({"click": {"browser": "Block"}})).unwrap();
    h.frames(1);
    h.step(&json!({"click": {"browser": "Cutter"}})).unwrap();
    h.frames(1);
    assert!(h.app.dialog.as_ref().is_some_and(|d| !d.inputs[0].items.is_empty() && !d.inputs[1].items.is_empty()), "Combine took target and tool");
    let picks = |h: &Harness| h.app.dialog.as_ref().map(|d| (d.active, d.inputs.iter().map(|i| i.items.clone()).collect::<Vec<_>>()));
    let before = picks(&h);
    let effect = h.app.session.status_items().into_iter().find(|e| e.command == "inspect.section").unwrap();
    let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
    h.step(&json!({"click":{"handle":format!("viewport_status:{}:key",item.id)}})).unwrap();
    h.frames(4);
    assert!(h.app.viewport_status.open_key.is_some(), "the chevron opens the details beside the dialog");
    assert!(crate::scenario::rect_of("viewport_status:card").is_some());
    assert!(h.app.dialog.is_some());
    assert!(!crate::ui_kit::details_field_owns_focus(&h.ctx), "opening the popup leaves the dialog's focus alone");
    assert_eq!(picks(&h), before, "the dialog keeps its picks and active input");
    let owner = crate::viewport_status::identity(&effect);
    let edit = V::Length { value: 8.0, units: "mm".into(), decimals: 2 };
    crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, DetailEvent::Change("offset".into(), edit));
    h.frames(2);
    assert!((h.app.session.section[0].origin.z - 8.0).abs() < 1e-9, "the offset changed live: {:?}", h.app.session.section[0].origin);
    assert!(h.app.dialog.is_some());
    assert_eq!(picks(&h), before);
    assert!(h.app.viewport_status.open_key.is_some());
    // Enter in the popup's field commits that field only; the dialog is not applied or closed.
    h.step(&json!({"click":{"handle":"details:field:offset"}})).unwrap();
    h.step(&json!({"text":"6"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(3);
    assert!((h.app.session.section[0].origin.z - 6.0).abs() < 1e-9, "Enter applied the offset: {:?}", h.app.session.section[0].origin);
    assert!(h.app.dialog.is_some(), "Enter in the popup field must not apply the command dialog");
    assert_eq!(picks(&h), before, "and the picks stay");
    assert_eq!(h.app.session.doc.features.len(), 2, "Combine did not run");
}

#[test]
fn summary_menu_keeps_tool_owned_row_clear_available() {
    let mut h = summary_three_effects();
    h.app.run("inspect.continuity", json!({"clear":true})).unwrap();
    h.app.start("inspect.continuity");
    let frames = (h.ctx.global_style().animation_time * 60.0).ceil() as usize + 2;
    h.frames(frames);
    assert!(h.app.tool.is_some());
    assert_eq!(h.app.session.status_items().len(), 3);
    h.step(&json!({"click":{"handle":"viewport_status:summary"}})).unwrap();
    h.frames(frames);
    assert!(any_popup_open(&h.ctx), "a Tool is not a higher modal owner");
    let section = h.app.session.status_items().into_iter().find(|item| item.id == solidcraft_engine::status_items::StatusId::Section).unwrap();
    let section = crate::viewport_status::presentation(&h.app, &section).unwrap();
    assert!(crate::scenario::rect_of(&format!("viewport_status:{}:close", section.id)).is_some(), "Summary exposes per-status Clear directly");
    h.step(&json!({"click":{"handle":format!("viewport_status:{}:close", section.id)}})).unwrap();
    assert!(h.app.session.section.is_empty());
    assert!(h.app.tool.is_some(), "row X retains the active Tool");
    assert!(h.app.session.analysis.is_some() && !h.app.session.continuity.is_empty());
}

#[test]
fn summary_popup_closes_on_preference_count_and_replacement_transitions() {
    for transition in ["disable", "count", "replace", "zero"] {
        let mut h = summary_three_effects();
        h.step(&json!({"click":{"handle":"viewport_status:summary"}})).unwrap();
        h.frames(3);
        assert!(any_popup_open(&h.ctx));
        match transition {
            "disable" => h.app.preferences.viewport_status_summary = false,
            "count" => {
                h.app.run("inspect.section", json!({"clear":true})).unwrap();
            }
            "replace" => {
                h.app.run("inspect.draft", json!({})).unwrap();
            }
            _ => crate::viewport_status::dispatch(&mut h.app, vec![crate::ui_kit::StatusAction::ClearAll]),
        }
        crate::viewport_status::reconcile(&mut h.app, &h.ctx);
        assert!(!any_popup_open(&h.ctx), "{transition} closes only the stale summary owner");
        assert!(!h.app.viewport_status.owns_focus(&h.ctx));
        h.frames(3);
        if transition == "zero" {
            assert!(h.app.session.status_items().is_empty());
        } else {
            assert!(h.app.session.analysis.is_some());
        }
    }
}

#[test]
fn summary_dispatch_reconciles_current_sources_hidden_items_and_actual_clear_failures() {
    use crate::ui_kit::StatusAction;
    let mut h = summary_three_effects();
    let old = h.app.session.status_items().into_iter().find(|e| e.command == "inspect.zebra").unwrap();
    let old = crate::viewport_status::presentation(&h.app, &old).unwrap().id;
    h.app.run("inspect.draft", json!({})).unwrap();
    crate::viewport_status::dispatch(&mut h.app, vec![StatusAction::Clear(old)]);
    assert!(h.app.session.analysis.is_some(), "stale identity cannot clear a replacement");
    // The host picker blocks actual command execution before engine dispatch.
    h.app.services.pick_open = Some(Box::new(|_| Box::pin(std::future::pending())));
    h.app.pick_open(|_, _| {});
    assert!(h.app.file_picker_busy());
    crate::viewport_status::dispatch(&mut h.app, vec![StatusAction::ClearAll]);
    assert_eq!(h.app.session.status_items().len(), 3, "failed commands never remove UI-owned copies");
    assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
    h.app.file_picker = None;
    h.app.preferences.viewport_section_status = false;
    crate::viewport_status::dispatch(&mut h.app, vec![StatusAction::ClearAll]);
    assert!(h.app.session.analysis.is_none() && h.app.session.continuity.is_empty());
    assert!(!h.app.session.section.is_empty(), "footer scope is currently represented effects only");
}

#[test]
fn summary_footer_pointer_and_native_keyboard_dispatch_clear_all_without_a_key_binding() {
    for keyboard in [false, true] {
        let mut h = summary_three_effects();
        h.step(&json!({"click":{"handle":"viewport_status:summary"}})).unwrap();
        h.frames(3);
        if keyboard {
            assert!(h.app.viewport_status.owns_focus(&h.ctx), "opening the badge keeps keyboard traversal at the status controls");
            // Follow real native focus traversal rather than assigning a widget ID.
            let footer = crate::scenario::rect_of("menu:viewport_status_clear_all").unwrap();
            let mut reached = false;
            for _ in 0..16 {
                h.step(&json!({"key":"Tab"})).unwrap();
                reached =
                    h.ctx.memory(|memory| memory.focused()).and_then(|id| h.ctx.read_response(id)).is_some_and(|response| response.rect == footer);
                if reached {
                    break;
                }
            }
            assert!(reached, "native Tab reaches the footer");
            h.step(&json!({"key":"Tab", "shift":true})).unwrap();
            assert!(h.ctx.memory(|memory| memory.focused()).and_then(|id| h.ctx.read_response(id)).is_some_and(|response| response.rect != footer));
            h.step(&json!({"key":"Tab"})).unwrap();
            h.step(&json!({"key":"Space"})).unwrap();
        } else {
            h.step(&json!({"click":{"handle":"menu:viewport_status_clear_all"}})).unwrap();
        }
        h.frames(3);
        assert!(h.app.session.status_items().is_empty());
        assert!(!any_popup_open(&h.ctx));
        assert!(crate::scenario::rect_of("viewport_status:summary").is_none());
    }
}

#[test]
fn summary_preferences_cancel_restores_layout_independently_of_all_effect_policies() {
    for saved in [false, true] {
        let mut h = summary_three_effects();
        h.call("ui.prefs", json!({"viewport_status_summary":saved}));
        h.call("ui.prefs", json!({"open":"Interface"}));
        h.call("ui.prefs", json!({"viewport_status_summary":!saved}));
        analysis_escape_relayout_frame(&mut h, |app| {
            assert_eq!(app.preferences.viewport_status_summary, saved);
            assert_eq!(app.session.status_items().len(), 3);
            assert!(!app.preferences.single_surface_analysis);
            assert!(app.preferences.viewport_analysis_status && app.preferences.viewport_section_status);
            assert!(app.preferences.persistent_ribbon_pressed);
        });
        h.frames(3);
        assert_eq!(crate::scenario::rect_of("viewport_status:summary").is_some(), saved);
    }
}

#[test]
fn a_section_card_shows_every_row_and_reads_like_its_pill() {
    // #10708: the card was cut off below Hatch (and Flip for a tilted plane), and showed
    // "15.000000 mm" and a normal with 16 digits. A tilted plane now reads as its origin plane
    // turned by its angles: (1, 1, 0) is XZ (Y) turned 45° about its y.
    use crate::ui_kit::DetailValue as V;
    for (plane, rows, turned) in [(json!("XZ"), 5, None), (json!({"origin":[20,15,10],"normal":[1,1,0]}), 5, Some(("Y", 45.0)))] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
        h.app.run("inspect.section", json!({"plane":plane,"offset":15})).unwrap();
        h.frames(3);
        let effect = h.app.session.status_items().remove(0);
        let owner = crate::viewport_status::identity(&effect);
        h.step(&json!({"click":{"handle":format!("viewport_status:{owner}:setting")}})).unwrap();
        h.frames(4);
        let card = crate::scenario::rect_of("viewport_status:card").expect("the card");
        let fields: Vec<_> = ["offset", "angle_x", "angle_y", "flip", "hatch"]
            .iter()
            .filter_map(|f| crate::scenario::rect_of(&format!("details:field:{f}")))
            .collect();
        assert_eq!(fields.len(), rows);
        assert!(fields.iter().all(|f| card.contains_rect(*f)), "{plane}: card {card:?}, rows {fields:?}");
        let description = crate::viewport_details::description(&h.app, &effect);
        assert!(description.settings.iter().any(|s| matches!(&s.value, V::Length { decimals: 2, .. })));
        if let Some((axis, angle)) = turned {
            assert!(description.settings.iter().any(|s| matches!(&s.value, V::Axis { current, .. } if current == axis)), "{plane}");
            assert!(description.settings.iter().any(|s| s.id == "angle_y" && matches!(s.value, V::Angle(a) if (a - angle).abs() < 1e-9)), "{plane}");
        }
    }
}

#[test]
fn status_item_actions_are_round_and_their_card_is_opaque() {
    use crate::ui_kit::{StatusItem, StatusKind, StatusPresentation, viewport_status_item};
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        let t = Tokens::get();
        let ctx = crate::fonts::test_context();
        let item = StatusItem {
            id: "round".into(),
            kind: StatusKind::Result,
            name: "Draft".into(),
            setting: "Z · 1°".into(),
            has_key: true,
            editable: false,
            clear_key: None,
        };
        let mut state = StatusPresentation::default();
        let mut draw = |input: egui::RawInput| {
            crate::test_support::frame(&ctx, input, |ui| {
                viewport_status_item(ui, &item, &mut state);
            })
        };
        draw(egui::RawInput::default());
        let mut actions = Vec::new();
        for part in ["key", "close"] {
            let rect = crate::scenario::rect_of(&format!("viewport_status:round:{part}")).unwrap();
            actions.push(rect);
            let hover = egui::RawInput { events: vec![egui::Event::PointerMoved(rect.center())], ..Default::default() };
            draw(hover.clone());
            let out = draw(hover);
            assert!(
                out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Circle(c) if c.center == rect.center() && c.fill == t.hover)),
                "dark {dark}: hovering {part} fills a circle"
            );
            assert!(
                !out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect.intersects(rect.shrink(1.0)) && r.rect.width() <= rect.width() + 2.0 && (r.fill != egui::Color32::TRANSPARENT || r.stroke.width > 0.0))),
                "dark {dark}: {part} draws no square box"
            );
        }
        let card = crate::ui_kit::viewport_status_card_frame();
        assert_eq!(card.fill.a(), 255, "dark {dark}: the card is opaque");
        assert!(card.stroke.width > 0.0 && card.shadow.blur > 0, "dark {dark}: the card has a border and a shadow");
        assert_eq!(card.corner_radius, egui::CornerRadius::same(t.radius_lg));
    }
    solidcraft_theme::set_dark(previous);
}

/// Notes (#1631): the callout is laid out in screen space at the projected anchor, so it
/// faces the camera at any rotation, follows the anchor, and hidden notes are not drawn.
#[test]
fn note_callouts_are_screen_facing_and_follow_the_anchor() {
    fn shot(h: &Harness) -> Vec<DrawnNote> {
        let proj = display_proj(&h.app);
        let mut out = Vec::new();
        draw(&h.ctx, |ui| out = note_callouts(&h.app, ui.painter(), &proj));
        out
    }
    let mut h = Harness::new();
    h.app.run("note.add", json!({"anchor": [10.0, 5.0, 20.0], "text": "Check clearance here."})).unwrap();
    h.settle();
    let first = shot(&h);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].text, "Check clearance here.");
    assert!(first[0].text_rect.width() > 0.0 && first[0].text_rect.height() > 0.0);

    // Another rotation: the same text, drawn at a new place — the callout faces the screen.
    h.call("ui.view", json!({"view": "front"}));
    h.settle();
    let second = shot(&h);
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].text, first[0].text);
    assert_ne!(second[0].anchor, first[0].anchor, "the anchor follows the model as it turns");

    // A hidden note is kept but not drawn.
    let id = h.app.session.doc.notes[0].id;
    h.app.run("note.update", json!({"note": id, "hidden": true})).unwrap();
    h.settle();
    assert!(shot(&h).is_empty());
}

/// Notes: a long note wraps inside its box. The box was sized from a layout wrapped at
/// `NOTE_WRAP_WIDTH` while the text was drawn on one line, so a sentence ran out of its box.
#[test]
fn a_long_note_wraps_inside_its_box() {
    let mut h = Harness::new();
    let text = "This is a test comment to check that a long note is drawn correctly in the viewport";
    h.app.run("note.add", json!({"anchor": [10.0, 5.0, 20.0], "text": text})).unwrap();
    h.settle();
    let proj = display_proj(&h.app);
    let mut out = Vec::new();
    draw(&h.ctx, |ui| out = note_callouts(&h.app, ui.painter(), &proj));
    assert_eq!(out.len(), 1);
    let note = &out[0];
    assert!(note.galley.rows.len() > 1, "a sentence wider than the callout wraps");
    assert!(note.galley.size().x <= NOTE_WRAP_WIDTH + 0.5);
    // What draw_notes actually paints: the wrapped text, inside the callout box.
    let output = draw(&h.ctx, |ui| draw_notes(&h.app, ui.painter(), &proj));
    let texts: Vec<_> = output.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some(t) } else { None }).collect();
    assert_eq!(texts.len(), 1, "one note, one text shape");
    let painted = texts[0];
    assert!(painted.galley.rows.len() > 1, "the painted text wraps");
    let drawn = Rect::from_min_size(painted.pos, painted.galley.size());
    assert!(note.text_rect.expand(0.5).contains_rect(drawn), "painted text {drawn:?} inside box {:?}", note.text_rect);
}

/// The notes on the design, as `note.list` reads them back: (id, anchor, text, hidden).
fn listed_notes(h: &mut Harness) -> Vec<(ObjectId, [f64; 3], String, bool)> {
    let list = h.app.session.execute("note.list", &json!({})).unwrap();
    list["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|n| {
            let a = |i: usize| n["anchor"][i].as_f64().unwrap_or(f64::NAN);
            (
                ObjectId::from_json(&n["id"]).unwrap_or(ObjectId::numbered(0)),
                [a(0), a(1), a(2)],
                n["text"].as_str().unwrap_or("").to_string(),
                n["hidden"].as_bool().unwrap_or(false),
            )
        })
        .collect()
}

/// A 40 x 30 x 10 block, its top face at z = 10, seen from the iso view at 1280 x 720.
fn notes_block() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"})).unwrap();
    h.run(&json!([{"call": "ui.resize", "params": {"width": 1280, "height": 720}}, {"call": "ui.view", "params": {"view": "iso"}}])).unwrap();
    h.settle();
    h
}

/// Add Note (#1631): a click on a face places the anchor at the point clicked, the text is typed
/// in the box at the callout (Shift+Enter for a new line), and Enter adds the note with
/// `note.add`, one undo step.
#[test]
fn add_note_pins_the_typed_text_where_the_face_was_clicked() {
    let mut h = notes_block();
    let undo = h.app.session.undo.len();
    h.run(&json!([
        {"start": "note.add"},
        {"expect": {"dialog": "Note("}},
        {"click": {"world": [15, 10, 10]}},
        {"text": "Check clearance"},
        {"key": "Enter", "shift": true},
        {"text": "with the lid"},
        {"key": "Enter"},
    ]))
    .unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "Enter adds the note and leaves the tool");
    let notes = listed_notes(&mut h);
    assert_eq!(notes.len(), 1, "{notes:?}");
    let (_, at, text, hidden) = &notes[0];
    assert_eq!(text, "Check clearance\nwith the lid");
    assert!(!hidden);
    // On the top face, under the click: z is the face's, x and y the clicked point to within a pixel.
    assert!((at[2] - 10.0).abs() < 1e-6, "{at:?}");
    assert!((at[0] - 15.0).abs() < 0.5 && (at[1] - 10.0).abs() < 0.5, "{at:?}");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(listed_notes(&mut h).is_empty());
}

/// #40210: a note takes the color chosen while it is added or edited; its callout is filled with
/// it and its text stays readable, in every built-in theme. A note without one looks as before.
#[test]
fn a_notes_callout_has_the_color_chosen_for_it() {
    use solidcraft_engine::doc::notes::NoteColor;
    let mut h = notes_block();
    let choose = |h: &mut Harness, color: Option<NoteColor>| match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(crate::dialogs::Kind::Note(k)) => k.color = color,
        other => panic!("not the note tool: {}", other.is_some()),
    };
    h.run(&json!([{"start": "note.add"}, {"click": {"world": [15, 10, 10]}}, {"text": "Deburr"}])).unwrap();
    choose(&mut h, Some(NoteColor::Yellow));
    h.run(&json!([{"key": "Enter"}])).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.notes[0].color, Some(NoteColor::Yellow));
    let id = h.app.session.doc.notes[0].id;
    let look = |h: &Harness| {
        let proj = display_proj(&h.app);
        let mut out = Vec::new();
        draw(&h.ctx, |ui| out = note_callouts(&h.app, ui.painter(), &proj));
        (out[0].fill, out[0].ink)
    };
    assert_eq!(Some(look(&h)), crate::model_notes::look(Some(NoteColor::Yellow), &Tokens::get()));

    crate::model_notes::edit(&mut h.app, id);
    h.settle();
    choose(&mut h, None);
    let undo = h.app.session.undo.len();
    h.run(&json!([{"key": "Enter"}])).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.notes[0].color, None);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    assert_eq!(look(&h), (Tokens::get().panel, Tokens::get().text), "without a color it looks as it always did");

    let mut themes = vec![("light", Tokens::light()), ("dark", Tokens::dark())];
    themes.extend(crate::theme_files::builtin().iter().map(|theme| (theme.id.as_str(), crate::theme_files::resolve(theme))));
    assert!(themes.len() > 4, "the built-in themes are installed");
    // The largest difference of any channel, the panel seen without what shows through it.
    let apart = |a: Color32, b: Color32| {
        let (a, b) = (a.to_srgba_unmultiplied(), b.to_srgba_unmultiplied());
        (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0)
    };
    for (name, t) in themes {
        let mut fills = Vec::new();
        for color in NoteColor::ALL {
            let (fill, ink) = crate::model_notes::look(Some(color), &t).unwrap();
            assert_eq!(fill.a(), 255, "{name}, {color:?}: what lies behind doesn't show through");
            let contrast = solidcraft_theme::contrast_ratio(ink, fill);
            assert!(contrast >= 4.5, "{name}, {color:?}: {contrast}");
            assert!(apart(fill, t.panel) >= 30, "{name}, {color:?}: {fill:?} on the panel {:?}", t.panel);
            for (other, seen) in &fills {
                assert!(apart(fill, *seen) >= 15, "{name}: {color:?} looks like {other:?}");
            }
            fills.push((color, fill));
        }
    }
}

/// Esc leaves Add Note and nothing behind, even with text typed.
#[test]
fn esc_cancels_add_note_and_leaves_nothing() {
    let mut h = notes_block();
    let undo = h.app.session.undo.len();
    h.run(&json!([
        {"start": "note.add"},
        {"click": {"world": [15, 10, 10]}},
        {"text": "Not this one"},
        {"key": "Escape"},
    ]))
    .unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "Esc leaves the tool");
    assert!(listed_notes(&mut h).is_empty());
    assert_eq!(h.app.session.undo.len(), undo, "no undo step");
}

/// Add Note from the command search or a key, without a pick, waits for one instead of failing,
/// and a programmatic `note.add` still opens nothing.
#[test]
fn add_note_from_search_waits_for_a_point_and_scripts_open_nothing() {
    let mut h = notes_block();
    h.app.start("note.add");
    h.settle();
    assert!(h.app.dialog.as_ref().is_some_and(|d| matches!(d.kind, crate::dialogs::Kind::Note(_))), "the tool waits for its point");
    assert!(h.app.status.as_ref().is_none_or(|(_, _, error)| !error), "no error: {:?}", h.app.status);
    crate::dialogs::cancel(&mut h.app);
    let reply = h.call("engine.execute", json!({"command": "note.add", "params": {"anchor": [1, 2, 3], "text": "From a script"}}));
    assert!(reply["result"]["note"].is_u64(), "{reply}");
    h.settle();
    assert!(h.app.dialog.is_none(), "a programmatic call opens no tool");
}

/// A note's callout: a double-click edits its text in place (`note.update`); selected, Delete
/// removes it (`note.delete`); undo brings it back; its right-click menu offers Edit, Hide and
/// Delete, and Hide keeps it saved but undrawn.
#[test]
fn a_note_callout_edits_deletes_and_hides_like_the_rest_of_the_model() {
    let mut h = notes_block();
    h.app.run("note.add", json!({"anchor": [20.0, 15.0, 10.0], "text": "Old text"})).unwrap();
    h.settle();
    let id = listed_notes(&mut h)[0].0;
    let callout = json!({"handle": format!("note:{id}")});

    // Double-click: the text is edited at the callout, Enter saves it, one undo step.
    let undo = h.app.session.undo.len();
    h.run(&json!([{"click": callout.clone()}, {"click": callout.clone(), "double": true}])).unwrap();
    assert!(
        h.app.dialog.as_ref().is_some_and(|d| matches!(&d.kind, crate::dialogs::Kind::Note(k) if k.note == Some(id))),
        "a double-click edits the note"
    );
    h.run(&json!([{"key": "A", "cmd": true}, {"text": "New text"}, {"key": "Enter"}])).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    let notes = listed_notes(&mut h);
    assert_eq!((notes.len(), notes[0].2.as_str(), notes[0].1), (1, "New text", [20.0, 15.0, 10.0]), "the text changes, the anchor stays");
    assert_eq!(h.app.session.undo.len(), undo + 1);

    // A click selects the note on its own; Delete removes it; undo brings it back.
    h.run(&json!([{"click": callout.clone()}])).unwrap();
    assert_eq!(h.app.viewport.notes.selected, Some(id));
    assert!(h.app.session.selection.is_empty(), "the face under the callout is not picked");
    h.run(&json!([{"key": "Delete"}])).unwrap();
    h.settle();
    assert!(listed_notes(&mut h).is_empty(), "Delete removes the selected note");
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    assert_eq!(listed_notes(&mut h).len(), 1, "undo restores it");

    // The right-click menu: Edit Note, Hide and Delete.
    let items: Vec<String> =
        crate::context_menu::items(&h.app, &crate::context_menu::Target::Note { id }).into_iter().map(|i| i.id).filter(|i| i != "-").collect();
    assert_eq!(items, ["ui.editNote", "ui.hideNote", "ui.deleteNote"]);
    let hide = crate::context_menu::items(&h.app, &crate::context_menu::Target::Note { id }).remove(1);
    crate::context_menu::run_item(&mut h.app, &hide, egui::Pos2::ZERO);
    h.settle();
    assert!(listed_notes(&mut h)[0].3, "Hide keeps the note, hidden");
    assert!(h.at(&callout).is_err(), "a hidden note has no callout");
}

/// #36559: Part of the requirements, in Add Note's panel: off for a new note, which is personal;
/// switched on, the note is added with it; a double-click on the note shows it as it is, and
/// switching it off makes the note personal again, one undo step each. Typing goes on after a
/// click on the switch.
#[test]
fn the_note_panels_switch_makes_a_note_part_of_the_requirements() {
    let mut h = notes_block();
    let flags = |h: &Harness| h.app.session.doc.notes.iter().map(|n| (n.text.clone(), n.requirement)).collect::<Vec<_>>();
    let switch = json!({"handle": "dialog:note_requirement"});
    let on = |h: &Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Note(k)) => k.requirement,
        _ => panic!("the note tool is open"),
    };
    h.run(&json!([{"start": "note.add"}, {"click": {"world": [15, 10, 10]}}, {"text": "Personal"}, {"key": "Enter"}])).unwrap();
    h.settle();
    assert_eq!(flags(&h), [("Personal".to_string(), false)], "off unless switched on");

    let undo = h.app.session.undo.len();
    h.run(&json!([{"start": "note.add"}, {"click": {"world": [30, 20, 10]}}, {"text": "Ream after"}, {"click": switch.clone()}])).unwrap();
    assert!(on(&h));
    h.run(&json!([{"text": " plating"}, {"key": "Enter"}])).unwrap();
    h.settle();
    assert_eq!(flags(&h)[1], ("Ream after plating".to_string(), true));
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");

    let callout = json!({"handle": format!("note:{}", h.app.session.doc.notes[1].id)});
    h.run(&json!([{"click": callout.clone()}, {"click": callout, "double": true}])).unwrap();
    assert!(on(&h), "the switch shows what the note is");
    h.run(&json!([{"click": switch}, {"key": "Enter"}])).unwrap();
    h.settle();
    assert_eq!(flags(&h)[1], ("Ream after plating".to_string(), false), "a personal note again, its text as it was");
    assert_eq!(h.app.session.undo.len(), undo + 2, "one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(flags(&h)[1].1);
}

/// Add Note Here, in the view's right-click menu over the model, starts the tool with its point
/// at the exact place right-clicked, so typing and Enter add the note there.
#[test]
fn add_note_here_anchors_at_the_right_clicked_point() {
    let mut h = notes_block();
    let [x, y] = h.at(&json!({"world": [10, 20, 10]})).unwrap();
    h.run(&json!([{"move": [x, y]}, {"click": [x, y], "button": "right"}])).unwrap();
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    assert!(items.iter().any(|i| i.id == "ui.addNoteHere"), "Add Note Here over the model");
    let picked = h.call("ui.menuPick", json!({"item": "ui.addNoteHere"}));
    assert!(picked["ok"].as_bool().unwrap_or(false), "{picked}");
    h.run(&json!([{"text": "Here"}, {"key": "Enter"}])).unwrap();
    h.settle();
    let notes = listed_notes(&mut h);
    assert_eq!(notes.len(), 1, "{notes:?}");
    let at = notes[0].1;
    assert!((at[2] - 10.0).abs() < 1e-6 && (at[0] - 10.0).abs() < 0.5 && (at[1] - 20.0).abs() < 0.5, "{at:?}");
    assert_eq!(notes[0].2, "Here");
}

/// #8120: while isolating, with no Isolate slot on the navigation bar, a status pill names the
/// Isolation and how much it hid; its close exits the isolation, and Escape never does.
#[test]
fn the_isolation_pill_shows_off_the_bar_and_its_close_exits_isolation() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0]})).unwrap();
    let kept = h.app.session.model.state().bodies[0].name.clone();
    h.app.run("browser.visibility", json!({"items": [kept], "visible": true, "isolate": true})).unwrap();
    h.settle();
    let isolate = |h: &Harness| h.app.session.status_items().into_iter().find(|e| e.id == solidcraft_engine::status_items::StatusId::Isolate);
    let effect = isolate(&h).expect("an Isolate status");
    let item = crate::viewport_status::presentation(&h.app, &effect).expect("a pill, the bar having no Isolate slot");
    assert_eq!((item.name.as_str(), item.setting.as_str()), ("Isolation", "1 hidden"));
    assert_eq!(item.clear_key.as_deref(), Some(crate::ui_kit::chord_label("Ctrl+Shift+I").as_str()), "its close names its own key, not Escape");
    let close = format!("viewport_status:{}:close", item.id);
    assert!(solidcraft_ui_registry::handle_at(&close).is_some(), "drawn with its close");
    h.app.preferences.escape_closes_analyses = true;
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(h.app.session.visibility.before_isolate.is_some(), "Escape never exits isolation");
    h.app.preferences.navigation_bar.slots.push("isolate".into());
    assert!(crate::viewport_status::presentation(&h.app, &effect).is_none(), "the bar's Isolate slot shows it instead");
    h.app.ui.show_navigation_bar = false;
    assert!(crate::viewport_status::presentation(&h.app, &effect).is_some(), "the bar hidden: the pill shows it");
    h.app.ui.show_navigation_bar = true;
    h.app.preferences.navigation_bar.slots.pop();
    h.settle();
    h.step(&json!({"click": {"handle": close}})).unwrap();
    assert!(h.app.session.visibility.before_isolate.is_none() && h.app.session.visibility.hidden_bodies.is_empty(), "isolation exited");
    assert!(isolate(&h).is_none());
}

/// #8120: with the view showing what an Isolate hid see-through or as edges, the bodies Isolate
/// hid are drawn and can be picked (never ones the user hid before it, which stay hidden); the
/// pill's details choose how.
#[test]
fn what_an_isolate_hid_shows_see_through_or_as_edges_and_can_be_picked() {
    use solidcraft_engine::schema::view_navigation::IsolateShow;
    let mut h = Harness::new();
    for (corner, name) in [([0, 0, 0], "A"), ([20, 0, 0], "B"), ([40, 0, 0], "C")] {
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": corner, "body_name": name})).unwrap();
    }
    h.app.run("browser.visibility", json!({"items": ["C"], "visible": false})).unwrap();
    h.app.run("browser.visibility", json!({"items": ["A"], "visible": true, "isolate": true})).unwrap();
    h.settle();
    assert_eq!(h.app.preferences.isolate_others, IsolateShow::Hidden, "hidden by default");
    assert!(crate::viewport::isolate_ghost(&h.app, "B").is_none());
    // The pill's details offer the choice, at Hidden.
    let effect = h.app.session.status_items().into_iter().find(|e| e.id == solidcraft_engine::status_items::StatusId::Isolate).unwrap();
    let details = crate::viewport_details::description(&h.app, &effect);
    let choice = details.settings.iter().find(|s| s.id == "show").expect("a choice of how the rest shows");
    assert!(!details.settings.iter().any(|s| s.id == "pick"), "no click choice while the parts are hidden");
    assert!(matches!(&choice.value, crate::ui_kit::DetailValue::Choice { selected: 0, options } if options.len() == 3));
    let owner = crate::viewport_status::identity(&effect);
    for (selected, show) in [(1, IsolateShow::Transparent), (2, IsolateShow::Wireframe)] {
        let value = crate::ui_kit::DetailValue::Choice { selected, options: Vec::new() };
        crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, crate::ui_kit::DetailEvent::Change("show".into(), value));
        h.settle();
        assert_eq!(h.app.preferences.isolate_others, show);
        assert_eq!(crate::viewport::isolate_ghost(&h.app, "B"), Some(show), "what the Isolate hid");
        assert!(crate::viewport::isolate_ghost(&h.app, "C").is_none(), "hidden before the Isolate: stays hidden");
        assert!(crate::viewport::isolate_ghost(&h.app, "A").is_none(), "shown: drawn as it is");
        assert!(!h.app.session.body_visible("B"), "still hidden in the design");
        assert!(crate::viewport::body_shown(&h.app, "B"), "drawn, so it can be picked");
        assert_eq!(
            crate::viewport::wire_ghost(&h.app, h.app.session.model.state().body("B").unwrap()),
            show == IsolateShow::Wireframe,
            "only edges: its faces don't pick"
        );
        let card = crate::viewport_details::description(&h.app, &effect);
        assert!(card.settings.iter().any(|s| s.id == "pick"), "the click choice shows while the parts are drawn");
        h.app.run("view.isolate_others", json!({"pick": false})).unwrap();
        assert!(!crate::viewport::body_shown(&h.app, "B"), "clicks go through");
        h.app.run("view.isolate_others", json!({"pick": true})).unwrap();
        assert!(!crate::viewport::body_shown(&h.app, "C"), "hidden before the Isolate: never picked");
        h.app.run("browser.opacity", json!({"percent": 0, "bodies": ["B"]})).unwrap();
        assert!(crate::viewport::isolate_ghost(&h.app, "B").is_none(), "at 0%: not drawn at all");
        assert!(!crate::viewport::body_shown(&h.app, "B"), "nor picked");
        h.app.run("browser.opacity", json!({"percent": 100, "bodies": ["B"]})).unwrap();
    }
    h.app.run("view.isolate_others", json!({"show": "hidden"})).unwrap();
    assert_eq!(h.app.preferences.isolate_others, IsolateShow::Hidden);
    assert!(crate::viewport::isolate_ghost(&h.app, "B").is_none());
    h.app.run("browser.unisolate", json!({})).unwrap();
    h.app.run("view.isolate_others", json!({"show": "transparent"})).unwrap();
    assert!(crate::viewport::isolate_ghost(&h.app, "B").is_none(), "nothing isolated: nothing ghosted");
}

/// A status posted on an app swapped into the harness before that app's first frame ages on the
/// harness clock too, not the wall clock: with the wall clock 20 s ahead it is gone after 400
/// frames (360 are six seconds).
#[test]
fn a_status_on_a_swapped_app_before_its_first_frame_ages_on_the_harness_clock_slow_machine() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.settle();
    crate::test_support::skip_wall_clock(20_000.0);
    *h.app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    h.app.home.open = false;
    h.app.set_status("Posted on a fresh app", false);
    h.frames(400);
    assert!(h.app.status.is_none(), "still there after 400 frames: {:?}", h.app.status);
}

/// The same with the harness clock far ahead of the wall clock (1200 frames, 20 s): the message
/// is still there after its first frame.
#[test]
fn a_status_on_a_swapped_app_before_its_first_frame_ages_on_the_harness_clock_fast_frames() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.frames(1200);
    *h.app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    h.app.home.open = false;
    h.app.set_status("Posted on a fresh app", false);
    h.frame();
    assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some("Posted on a fresh app"));
}

/// Project to Surface keeps a curve picked from another sketch lit in the selection colour, as it
/// does a curve of the open sketch, through the right-click that ends the picks (#15083).
#[test]
fn a_curve_picked_from_another_sketch_stays_lit() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "diameter": 40})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance": 50})).unwrap();
    // On XZ the sketch's y runs along world -Z: l0 runs x -8..8 at z 10, y 40.
    let src = h.app.run("sketch.create", json!({"plane": "XZ", "offset": 40})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points": [[-8, -10], [8, -10], [8, -30], [-8, -30]], "closed": true, "ids": ["l0", "l1", "l2", "l3"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.call("ui.view", json!({"view": "iso"}));
    h.step(&json!({"start": "sketch.project_to_surface"})).unwrap();
    h.settle();
    h.app.viewport.hover = None;
    let proj = display_proj(&h.app);
    let sel = Tokens::view().sel_edge;
    let middle = proj.to_screen(cad_values::Vec3::new(0.0, 40.0, 10.0)).unwrap();
    fn lit(shape: &Shape, sel: Color32, at: Pos2) -> bool {
        let near =
            |pts: &[Pos2]| pts.windows(2).any(|w| ((w[0].x + w[1].x) / 2.0 - at.x).abs() < 20.0 && ((w[0].y + w[1].y) / 2.0 - at.y).abs() < 20.0);
        match shape {
            Shape::LineSegment { points, stroke } => stroke.color == sel && stroke.width >= 3.0 && near(points),
            Shape::Path(p) => matches!(p.stroke.color, egui::epaint::ColorMode::Solid(c) if c == sel) && p.stroke.width >= 3.0 && near(&p.points),
            Shape::Vec(shapes) => shapes.iter().any(|s| lit(s, sel, at)),
            _ => false,
        }
    }
    let paint = |h: &Harness| {
        let tool = h.app.tool.clone().unwrap();
        draw(&h.ctx, |ui| crate::tools::preview(&h.app, &tool, ui.painter(), &proj))
    };
    assert!(!paint(&h).shapes.iter().any(|s| lit(&s.shape, sel, middle)), "nothing is picked yet");
    h.app.tool.as_mut().unwrap().picks.push(json!({"sketch": src, "curve": "l0"}).to_string());
    assert!(paint(&h).shapes.iter().any(|s| lit(&s.shape, sel, middle)), "the picked curve is lit");
    h.app.tool.as_mut().unwrap().picks.push("|".into());
    assert!(paint(&h).shapes.iter().any(|s| lit(&s.shape, sel, middle)), "and stays lit after the right-click");
}

#[test]
fn notices_stack_status_above_safe_graphics_in_both_placements() {
    for place in [ToastPlace::Corner, ToastPlace::Centre] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.toast_place = place;
        h.app.safe_graphics = true;
        h.frames(3);
        let alone = crate::scenario::rect_of("toast:safe_graphics").unwrap();
        h.app.set_status("Opened", false);
        h.frames(2);
        let bottom = crate::scenario::rect_of("toast:safe_graphics").unwrap();
        let top = crate::scenario::rect_of("toast").unwrap();
        assert_eq!(alone, bottom);
        assert!((bottom.top() - top.bottom() - Tokens::get().space_8).abs() < 0.01);
        let alignment = match place {
            ToastPlace::Corner => bottom.right() - top.right(),
            ToastPlace::Centre => bottom.center().x - top.center().x,
        };
        assert!(alignment.abs() < 0.01);
    }
}

#[test]
fn viewport_overlay_describes_the_anchored_status_fixture_and_render_message() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.viewport_analysis_status = true;
    h.app.run("inspect.zebra", json!({"stripes":14.5})).unwrap();
    crate::viewport_status_fixture::control(&mut h.app, &json!({"preset":"row"})).unwrap();
    h.app.viewport.gpu_preparing = true;
    let reply = h.call("ui.describe", json!({"module":"viewport_overlay"}));
    let module = &reply["result"]["modules"][0];
    assert_eq!(module["role"], "viewport_overlay");
    let children = module["root"]["kind"]["group"]["children"].as_array().unwrap();
    let zebra = children.iter().find(|n| n["id"].as_str().unwrap().starts_with("viewport_overlay/status/")).unwrap();
    assert_eq!(zebra["kind"]["status_item"]["value"]["msg"]["id"], "ui.viewport_status_stripes");
    assert_eq!(zebra["hints"]["anchor"], json!({"viewport":"top_centre"}));
    let statuses: Vec<_> = children.iter().filter(|n| n["id"].as_str().unwrap().starts_with("viewport_overlay/fixture/")).collect();
    assert_eq!(statuses.len(), 2);
    assert_eq!(statuses[0]["id"], "viewport_overlay/fixture/zebra");
    assert_eq!(statuses[1]["kind"]["status_item"]["value"]["user"], "Z 20 mm");
    assert!(statuses.iter().all(|n| n["hints"]["anchor"] == json!({"viewport":"top_centre"})));
    let preparing = children.iter().find(|n| n["id"] == "viewport_overlay/preparing").unwrap();
    assert_eq!(preparing["kind"]["text"]["text"]["msg"]["id"], "starting.view");
    assert_eq!(preparing["hints"]["anchor"], json!({"viewport":"centre"}));
}

/// #29997 review: two windows share one egui context, and the agent's chip with its Stop button
/// is kept per window. A chip drawn in a narrow window at the place where a wider window has a
/// dimension's value takes no press of the wider window, and still takes those of its own.
#[test]
fn the_agent_chip_takes_presses_only_in_the_window_it_was_drawn_in() {
    let ctx = egui::Context::default();
    let (wide, narrow) = (egui::ViewportId::ROOT, egui::ViewportId::from_hash_of("narrow window"));
    let chip = Rect::from_min_size(pos2(380.0, 20.0), vec2(120.0, 28.0));
    remember_agent_chip(&ctx, narrow, chip);
    let p = chip.center();
    assert!(agent_chip_at(&ctx, narrow, p), "its own window's press is the chip's");
    assert!(!agent_chip_at(&ctx, wide, p), "the other window's press stays the value's");
    remember_agent_chip(&ctx, wide, Rect::from_min_size(pos2(900.0, 20.0), vec2(120.0, 28.0)));
    assert!(agent_chip_at(&ctx, narrow, p), "a chip drawn in the other window leaves this one's");
}

/// #7961: an edge's highlight looked up the normals beside it with one pass over every vertex of
/// the body's mesh per edge (a thread's edge of 296 pieces held a hover 7.6 s). With the mesh's
/// lookup kept ([`edge_normals_of`]), every edge of a box costs no further pass, and each gets
/// the normals the one-edge lookup finds, bit for bit.
#[test]
fn a_kept_lookup_lights_every_edge_of_a_mesh_from_one_pass() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &serde_json::json!({"length": 40, "width": 20, "height": 10})).unwrap();
    let m = s.world_state().unwrap().bodies[0].mesh();
    assert!(m.edges.len() >= 12, "a box's edges");
    let fresh: Vec<_> = m.edges.iter().map(|e| edge_normal_lookup(&m, [e.as_slice()])(e)).collect();
    MESH_PASSES.with(|c| c.set(0));
    edge_normals_of(&m);
    edge_normals_of(&m);
    let kept: Vec<_> = m.edges.iter().map(|e| edge_normals(&m, e)).collect();
    assert_eq!(MESH_PASSES.with(std::cell::Cell::get), 1, "one pass for every edge");
    assert_eq!(kept, fresh, "the same normals as the one-edge lookup");
}

/// A tool's window at the right edge that ends above the corner leaves the toasts in the corner,
/// under it, as without the window (#27918): the strip beside the window is the column's largest
/// free part, but too narrow for a toast, which then moved left of the window.
#[test]
fn corner_toasts_stay_in_the_corner_under_a_window_that_ends_above_it() {
    let t = Tokens::get();
    let view = Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 886.0));
    let axis = Rect::from_min_max(pos2(1600.0 - 8.0 - 110.0, 8.0), pos2(1592.0, 118.0));
    let window = Rect::from_min_max(pos2(1330.0, 278.0), pos2(1592.0, 795.0));
    let free = super::corner_band(view, &[axis, window]).unwrap_or(Rect::NOTHING);
    assert!((free.right() - (view.right() - t.space_8)).abs() < 0.01, "{free:?}");
    assert!((free.bottom() - (view.bottom() - t.space_8)).abs() < 0.01, "{free:?}");
    assert!(free.width() >= TOAST_WIDTH - 0.5 && !free.intersects(window), "{free:?}");
    // In the window: a toast opened with a tool's window lies where it lay without one.
    use crate::ui_kit::NavigationEdge;
    for edge in [NavigationEdge::Top, NavigationEdge::Bottom] {
        for mode in [LayoutMode::Floating, LayoutMode::Docked] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.call("ui.set", json!({"layout": mode}));
            h.app.preferences.navigation_bar.edge = edge;
            h.call("ui.resize", json!({"width":1600,"height":1000}));
            h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
            let mut toasts = Vec::new();
            for dialog in [false, true] {
                if dialog {
                    h.app.start("solid.fillet");
                }
                h.app.status = Some(("Viewport message".into(), h.app.status_now_ms(), false));
                h.frames(3);
                assert_eq!(h.app.dialog.is_some(), dialog);
                toasts.push(crate::scenario::rect_of("toast").unwrap_or(Rect::NOTHING));
            }
            assert!(toasts[0].is_positive() && toasts[0] == toasts[1], "{edge:?} {mode:?}: {toasts:?}");
            // A stack too tall for the room under the window is all shown, beside the window as
            // before, never cut down to what fits under it.
            let long = "A message long enough to wrap onto several lines of the toast, so that it needs more room than the corner under the window has left for it, which is only a line or two.";
            h.app.status = Some((long.repeat(4), h.app.status_now_ms(), false));
            h.frames(3);
            let toast = crate::scenario::rect_of("toast").unwrap_or(Rect::NOTHING);
            let window = crate::shell::covered_rects(&h.app)
                .into_iter()
                .find(|r| r.left() > 1000.0 && r.top() > 200.0 && r.bottom() < 900.0)
                .unwrap_or(Rect::NOTHING);
            assert!(window.is_positive(), "{edge:?} {mode:?}: the tool's window");
            assert!(toast.is_positive() && !toast.intersects(window) && toast.right() <= window.left(), "{edge:?} {mode:?}: {toast:?} {window:?}");
        }
    }
}

/// #38920: the direction of the three analyses is taken from the selected face, edge, axis or
/// plane, and turned round, with the analysis's other settings kept.
#[test]
fn an_analysis_takes_its_direction_from_the_selection_and_reverses_it() {
    use solidcraft_engine::status_items::StatusSetting as S;
    fn direction(h: &Harness) -> [f64; 3] {
        match h.app.session.status_items().remove(0).setting {
            S::Draft { pull, angle_deg } => {
                assert_eq!(angle_deg, 3.5);
                pull
            }
            S::Accessibility { direction } => direction,
            S::Overhang { direction, angle_deg, angle_tolerance_deg } => {
                assert_eq!((angle_deg, angle_tolerance_deg), (40.0, 0.05));
                direction
            }
            other => panic!("{other:?}"),
        }
    }
    let near = |got: [f64; 3], want: [f64; 3]| assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{got:?} is not {want:?}");
    let refused = |h: &mut Harness, press: &dyn Fn(&mut Harness, &str)| {
        h.app.status = None;
        press(h, "direction_selection");
        let status = h.app.status.as_ref().expect("a message");
        assert!(status.0 == tr!("ui.details_use_selection_none") && status.2, "{status:?}");
    };
    for (command, params) in [
        ("inspect.draft", json!({"angle":3.5})),
        ("inspect.accessibility", json!({})),
        ("inspect.overhang", json!({"angle":40,"angle_tolerance_deg":0.05})),
    ] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.cylinder", json!({"base":[0,0,0],"axis":[1,2,2],"diameter":10,"height":30,"body_name":"Pin"})).unwrap();
        h.app.run("construct.plane.offset", json!({"base":"YZ","offset":5,"name":"Bed"})).unwrap();
        h.app.run(command, params).unwrap();
        let key = crate::viewport_status::identity(&h.app.session.status_items()[0]);
        let press = |h: &mut Harness, id: &str| {
            let ctx = h.ctx.clone();
            crate::viewport_details::dispatch(&mut h.app, &ctx, &key, crate::ui_kit::DetailEvent::Action(id.into()));
        };
        let effect = h.app.session.status_items().remove(0);
        let actions: Vec<_> = crate::viewport_details::description(&h.app, &effect).actions.into_iter().map(|(id, _)| id).collect();
        assert_eq!(actions, ["direction_selection", "direction_reverse"], "{command}");
        let start = direction(&h);

        // Nothing selected: the direction stays, and a message says what to select.
        h.app.session.selection.clear();
        refused(&mut h, &press);
        assert_eq!(direction(&h), start, "{command}");

        // The round face gives the pin's axis, and Reverse the opposite.
        let state = h.app.session.world_state().unwrap();
        let faces = state.body("Pin").unwrap().body.face_count();
        let round = (0..faces).find(|&index| crate::dialogs::planar_face(&h.app.session, "Pin", index).is_none()).unwrap();
        h.app.session.selection = vec![Sel::Face { body: "Pin".into(), index: round, point: Vec3::ZERO }];
        press(&mut h, "direction_selection");
        near(direction(&h), [1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0]);
        press(&mut h, "direction_reverse");
        near(direction(&h), [-1.0 / 3.0, -2.0 / 3.0, -2.0 / 3.0]);

        // Each flat end gives its own normal, out of the material.
        let ends: Vec<_> = (0..faces).filter_map(|index| Some((index, crate::dialogs::planar_face(&h.app.session, "Pin", index)?.1))).collect();
        assert_eq!(ends.len(), 2);
        for (index, normal) in ends {
            h.app.session.selection = vec![Sel::Face { body: "Pin".into(), index, point: Vec3::ZERO }];
            press(&mut h, "direction_selection");
            near(direction(&h), [normal.x, normal.y, normal.z]);
        }

        // An origin axis and a construction plane; two picks leave the direction as it is.
        let axis = Sel::Axis { name: "Y".into(), feature: None };
        h.app.session.selection = vec![axis.clone()];
        press(&mut h, "direction_selection");
        near(direction(&h), [0.0, 1.0, 0.0]);
        let plane = Sel::Plane { name: "Bed".into(), feature: None };
        h.app.session.selection = vec![plane.clone()];
        press(&mut h, "direction_selection");
        near(direction(&h), [1.0, 0.0, 0.0]);
        h.app.session.selection = vec![axis, plane];
        refused(&mut h, &press);
        near(direction(&h), [1.0, 0.0, 0.0]);
    }
}

/// At 100 mm radius the 0.01° arc stays within 0.000000381 mm of its chord. Even when
/// drawn straight, it gives the same Z axis as a quarter turn.
#[test]
fn an_analysis_uses_the_circle_axis_even_for_a_short_arc() {
    use solidcraft_engine::status_items::StatusSetting;
    use solidcraft_kernel::EdgeCurveKind;

    for angle in ["0.01 deg", "90 deg"] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XZ","name":"Profile"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[90,0],"p1":[100,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.revolve", json!({"sketch":"Profile","axis":"Z","angle":angle,"body_name":"Ring"})).unwrap();
        let state = h.app.session.world_state().unwrap();
        let ring = state.body("Ring").unwrap();
        let index = (0..ring.body.edge_count())
            .find(|&i| matches!(ring.body.edge_curve_kind(i), EdgeCurveKind::Circle { radius, .. } if (radius - 100.0).abs() < 1e-9))
            .expect("outer circular edge");
        let point = ring.mesh().edges[index][0];
        h.app.run("inspect.accessibility", json!({"direction":[1,0,0]})).unwrap();
        let key = crate::viewport_status::identity(&h.app.session.status_items()[0]);
        h.app.session.selection = vec![Sel::Edge { body: "Ring".into(), index, point }];
        for (action, want) in [("direction_selection", [0.0, 0.0, 1.0]), ("direction_reverse", [0.0, 0.0, -1.0])] {
            crate::viewport_details::dispatch(&mut h.app, &h.ctx, &key, crate::ui_kit::DetailEvent::Action(action.into()));
            let StatusSetting::Accessibility { direction } = h.app.session.status_items().remove(0).setting else { panic!("expected Accessibility") };
            assert_eq!(direction, want, "{angle} {action}");
        }
    }
}

/// #38920: a straight edge and a sketch line give an analysis their direction, and so does a part's
/// origin plane picked by its Browser row while the part's Origin folder is off, as it is by default.
#[test]
fn an_analysis_takes_its_direction_from_an_edge_a_sketch_line_and_a_hidden_origin_plane() {
    use solidcraft_engine::status_items::StatusSetting;
    let mut h = Harness::new();
    h.app.home.open = false;
    let part = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":part,"translate":[60,40,0],"axis":[0,0,1],"angle":"90 deg"})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":20,"height":30,"body_name":"Box"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[30,40]],"ids":["slope"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("inspect.accessibility", json!({})).unwrap();
    assert!(h.app.session.visibility.shown_component_origins.is_empty(), "the part's Origin is off");
    let near = |got: [f64; 3], want: [f64; 3]| assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{got:?} is not {want:?}");
    let along = |h: &mut Harness, sel: Sel, want: [f64; 3]| {
        let effect = h.app.session.status_items().remove(0);
        let key = crate::viewport_status::identity(&effect);
        let ctx = h.ctx.clone();
        h.app.session.selection = vec![sel.clone()];
        crate::viewport_details::dispatch(&mut h.app, &ctx, &key, crate::ui_kit::DetailEvent::Action("direction_selection".into()));
        let StatusSetting::Accessibility { direction: [x, y, z] } = h.app.session.status_items().remove(0).setting else { panic!("{sel:?}") };
        // Either way along it: `want` has no negative number.
        near([x, y, z].map(f64::abs), want);
    };
    along(&mut h, Sel::SketchCurve { id: "slope".into(), sketch: Some(sketch) }, [0.6, 0.8, 0.0]);
    // Turned a quarter about Z, the part's YZ plane faces along the world's Y.
    along(&mut h, Sel::Plane { name: solidcraft_engine::origins::key(&[part], "YZ"), feature: None }, [0.0, 1.0, 0.0]);
    let edges = {
        let mesh = crate::open_meshing::session_world(&h.app.session).body("Box").unwrap().mesh();
        mesh.edges.iter().map(|edge| (*edge.first().unwrap(), *edge.last().unwrap())).collect::<Vec<_>>()
    };
    assert_eq!(edges.len(), 12);
    for (index, (a, b)) in edges.into_iter().enumerate() {
        // A box's edge runs along the one axis its ends differ on.
        let way = [(a.x, b.x), (a.y, b.y), (a.z, b.z)].map(|(from, to)| if (from - to).abs() < 1e-6 { 0.0 } else { 1.0 });
        along(&mut h, Sel::Edge { body: "Box".into(), index, point: a }, way);
    }
}

fn inspect_pick_event(h: &mut Harness, event: crate::ui_kit::DetailEvent) {
    let owner = crate::viewport_status::identity(&h.app.session.status_items()[0]);
    crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, event);
}

fn inspect_pick_start(h: &mut Harness) {
    h.app.preferences.viewport_status_details = true;
    h.app.preferences.viewport_analysis_status = true;
    h.app.viewport_status.open_key = Some(crate::viewport_status::identity(&h.app.session.status_items()[0]));
    inspect_pick_event(h, crate::ui_kit::DetailEvent::Action("direction_pick".into()));
    assert!(crate::viewport_details::pick::active(&h.app));
}

#[test]
fn inspect_pick_distinguishes_a_rotated_axis_and_the_normal_at_the_clicked_point() {
    use crate::ui_kit::{DetailEvent as E, DetailValue as V};
    use crate::viewport_details::pick;
    use solidcraft_engine::status_items::StatusSetting as S;
    let mut h = Harness::new();
    h.app.home.open = false;
    let part = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.cylinder", json!({"base":[0,0,0],"axis":[2,-1,2],"diameter":12,"height":30,"body_name":"Pin"})).unwrap();
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":part,"translate":[60,40,0],"axis":[0,0,1],"angle":"90 deg"})).unwrap();
    // A quarter turn takes the local axis to (1,2,2)/3. Halfway along it is (65,50,10).
    // The chosen radius (4,2,-4) is perpendicular to it and has length 6.
    let axis = Vec3::new(1.0, 2.0, 2.0) / 3.0;
    let normal = Vec3::new(2.0, 1.0, -2.0) / 3.0;
    let point = Vec3::new(69.0, 52.0, 6.0);
    let ray = (Vec3::new(85.0, 60.0, -10.0), -normal);
    let state = h.app.session.world_state().unwrap();
    let pin = state.bodies.iter().find(|b| b.name.contains("Pin")).unwrap();
    let index = (0..pin.body.face_count()).find(|&i| crate::dialogs::planar_face(&h.app.session, &pin.name, i).is_none()).unwrap();
    let hit = crate::viewport::Hit::Face { body: pin.name.clone(), index, point };
    let choose = |h: &mut Harness, selected| inspect_pick_event(h, E::Change("pick_kind".into(), V::Choice { selected, options: Vec::new() }));
    let before = (h.app.session.doc.to_json(), h.app.session.undo.len());
    for (command, args) in [
        ("inspect.draft", json!({"angle":3.5})),
        ("inspect.accessibility", json!({})),
        ("inspect.overhang", json!({"angle":40,"angle_tolerance_deg":0.05})),
    ] {
        h.app.run(command, args).unwrap();
        let initial = h.app.session.analysis;
        inspect_pick_start(&mut h);
        assert!(pick::viewport_click(&mut h.app, Some(&hit), ray));
        assert!(pick::preview(&h.app).is_none(), "a round wall needs a choice");
        inspect_pick_event(&mut h, E::Action("pick_apply".into()));
        assert_eq!(h.app.session.analysis, initial);
        choose(&mut h, 2);
        let (at, v) = pick::preview(&h.app).unwrap();
        assert!((at - point).len() < 1e-7 && (v - normal).len() < 1e-7, "{at:?} {v:?}");
        choose(&mut h, 1);
        assert!((pick::preview(&h.app).unwrap().1 - axis).len() < 1e-7);
        inspect_pick_event(&mut h, E::Change("pick_reverse".into(), V::Check(true)));
        assert!((pick::preview(&h.app).unwrap().1 + axis).len() < 1e-7);
        assert_eq!(h.app.session.analysis, initial);
        inspect_pick_event(&mut h, E::Action("pick_apply".into()));
        let direction = match h.app.session.status_items().remove(0).setting {
            S::Draft { pull, angle_deg } => {
                assert_eq!(angle_deg, 3.5);
                pull
            }
            S::Accessibility { direction } => direction,
            S::Overhang { direction, angle_deg, angle_tolerance_deg } => {
                assert_eq!((angle_deg, angle_tolerance_deg), (40.0, 0.05));
                inspect_pick_event(&mut h, E::Action("overhang_report".into()));
                let report: serde_json::Value = serde_json::from_str(h.app.clipboard_text.as_deref().unwrap()).unwrap();
                assert_eq!(report["angle_deg"], 40.0);
                assert_eq!(report["angle_tolerance_deg"], 0.05);
                let build: [f64; 3] = serde_json::from_value(report["direction"].clone()).unwrap();
                assert!((Vec3::from(build) + axis).len() < 1e-7);
                direction
            }
            other => panic!("{other:?}"),
        };
        assert!((Vec3::from(direction) + axis).len() < 1e-7);
        assert!(pick::preview(&h.app).is_none());
        inspect_pick_start(&mut h);
        assert!(pick::viewport_click(&mut h.app, Some(&hit), ray));
        choose(&mut h, 2);
        inspect_pick_event(&mut h, E::Action("pick_apply".into()));
        let direction = match h.app.session.status_items().remove(0).setting {
            S::Draft { pull, .. } => pull,
            S::Accessibility { direction } | S::Overhang { direction, .. } => direction,
            other => panic!("{other:?}"),
        };
        assert!((Vec3::from(direction) - normal).len() < 1e-7);
    }
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), before);
}

#[test]
fn inspect_pick_rejects_misses_and_never_resurrects_a_previous_analysis() {
    use crate::ui_kit::DetailEvent as E;
    use crate::viewport_details::pick;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.cylinder", json!({"base":[0,0,0],"axis":[0,0,1],"height":30,"diameter":10,"body_name":"Pin"})).unwrap();
    h.app.run("inspect.draft", json!({"pull":[1,2,2],"angle":3})).unwrap();
    let original = h.app.session.analysis;
    let selection = h.app.session.selection.clone();
    let axis = Sel::Axis { name: "Y".into(), feature: None };
    inspect_pick_start(&mut h);
    assert!(pick::browser_click(&mut h.app, Some(&axis), None));
    assert_eq!(pick::preview(&h.app).unwrap().1, Vec3::Y);
    let miss = crate::viewport::Hit::Face { body: "Pin".into(), index: 0, point: Vec3::ZERO };
    assert!(pick::viewport_click(&mut h.app, Some(&miss), (Vec3::new(50.0, 50.0, 0.0), Vec3::Z)));
    assert!(pick::preview(&h.app).is_none());
    inspect_pick_event(&mut h, E::Action("pick_apply".into()));
    assert_eq!(h.app.session.analysis, original);
    assert!(pick::browser_click(&mut h.app, Some(&axis), None));
    inspect_pick_event(&mut h, E::Action("pick_cancel".into()));
    assert!(!pick::active(&h.app));
    assert_eq!(h.app.session.analysis, original);
    assert_eq!(h.app.session.selection, selection);
    inspect_pick_start(&mut h);
    assert!(pick::browser_click(&mut h.app, Some(&axis), None));
    h.app.run("inspect.accessibility", json!({})).unwrap();
    h.app.run("inspect.draft", json!({"pull":[1,2,2],"angle":3})).unwrap();
    assert!(!pick::active(&h.app));
    inspect_pick_event(&mut h, E::Action("pick_apply".into()));
    assert_eq!(h.app.session.analysis, original);
}

fn click_inspect_control(h: &mut Harness, name: &str) {
    use crate::scenario::rect_of;
    let button = rect_of(name).unwrap();
    let at = button.center();
    h.frame_with(vec![egui::Event::PointerMoved(at)]);
    assert_eq!(rect_of(name), Some(button));
    assert!(rect_of("viewport_status:card").unwrap().contains_rect(button));
    let caption = rect_of("details:caption").unwrap();
    h.frame_with(crate::test_support::pointer(at, true));
    h.frame_with(crate::test_support::pointer(at, false));
    assert!(!button.intersects(caption), "{name}: {button:?} overlaps {caption:?}");
}

fn open_inspect_card(h: &mut Harness, width: u32, height: u32, command: &str, params: serde_json::Value) {
    h.app.home.open = false;
    h.call("ui.resize", json!({"width":width,"height":height}));
    h.call("ui.prefs", json!({"viewport_status_details":true,"viewport_analysis_status":true}));
    h.app.run(command, params).unwrap();
    h.frames(3);
    let owner = crate::viewport_status::identity(&h.app.session.status_items()[0]);
    h.step(&json!({"click":{"handle":format!("viewport_status:{owner}:key")}})).unwrap();
    h.frames(4);
    let footer = crate::scenario::rect_of("details:actions").unwrap();
    for action in ["direction_selection", "direction_reverse"] {
        assert!(footer.contains_rect(crate::scenario::rect_of(&format!("details:action:{action}")).unwrap()));
    }
}

#[test]
fn inspect_pick_card_preview_and_escape_keep_the_working_direction() {
    use crate::viewport_details::pick;
    for (width, height) in [(1280, 720), (900, 600)] {
        let mut h = Harness::new();
        h.app.run("construct.plane.offset", json!({"base":"YZ","offset":5,"name":"Bed"})).unwrap();
        open_inspect_card(&mut h, width, height, "inspect.draft", json!({"pull":[1,2,2],"angle":3}));
        let original = h.app.session.analysis;
        click_inspect_control(&mut h, "details:action:direction_pick");
        h.frames(3);
        assert!(pick::active(&h.app));
        // A click in the model normally dismisses the card. While picking it must stay open.
        let outside = h.app.viewport.layout.as_ref().unwrap().viewport.right_bottom() - vec2(60.0, 60.0);
        h.call("ui.click", json!({"x":outside.x,"y":outside.y}));
        h.frames(3);
        assert!(pick::active(&h.app));
        assert_eq!(h.app.session.analysis, original);
        assert!(pick::browser_click(&mut h.app, Some(&Sel::Plane { name: "Bed".into(), feature: None }), None));
        h.frames(3);
        assert_eq!(pick::preview(&h.app).unwrap().1, Vec3::X);
        click_inspect_control(&mut h, "details:field:pick_reverse");
        h.frames(2);
        assert_eq!(pick::preview(&h.app).unwrap().1, -Vec3::X);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert!(!pick::active(&h.app));
        assert_eq!(h.app.session.analysis, original);
    }
}

#[test]
fn inspect_pick_card_shows_the_complete_vector_and_applied_key() {
    use crate::scenario::rect_of;
    use crate::viewport_details::pick;
    for (width, height) in [(1280, 720), (900, 600)] {
        let mut h = Harness::new();
        h.app.run("construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[1,0.001,2]},"name":"Guide"})).unwrap();
        open_inspect_card(&mut h, width, height, "inspect.draft", json!({"angle":3}));
        click_inspect_control(&mut h, "details:action:direction_pick");
        h.frames(3);
        assert!(pick::browser_click(&mut h.app, Some(&Sel::Axis { name: "Guide".into(), feature: None }), None));
        h.frames(4);
        click_inspect_control(&mut h, "details:field:pick_reverse");
        h.frames(3);
        let preview = pick::preview(&h.app).unwrap().1;
        assert!(preview.y < 0.0 && preview.y > -0.005);
        // A truncated galley still carries its entire source string.
        let body = rect_of("details:body").unwrap();
        for expected in [tr!("ui.details_pull"), "(-0.45, 0.00, -0.89)"] {
            let mut shown = false;
            for clipped in &h.shapes {
                crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                    if let egui::Shape::Text(text) = shape
                        && text.galley.text() == expected
                        && !text.galley.elided
                    {
                        let rect = text.visual_bounding_rect();
                        shown |= body.contains_rect(rect) && clipped.clip_rect.contains_rect(rect);
                    }
                });
            }
            assert!(shown, "{width}: missing or clipped {expected}");
        }
        click_inspect_control(&mut h, "details:action:pick_apply");
        h.frames(4);
        assert!(!pick::active(&h.app));
        let Some(solidcraft_engine::SurfaceAnalysis::Draft { pull, .. }) = h.app.session.analysis else { panic!("expected Draft") };
        assert!((pull - preview).len() < 1e-12);
        let body = rect_of("details:body").unwrap();
        let last = || rect_of("details:key:2").unwrap();
        if height == 600 && last().bottom() > body.bottom() + 1.0 {
            h.call("ui.scroll", json!({"x":body.center().x,"y":body.center().y,"delta":-1800}));
            h.frames(6);
        }
        assert!(body.expand(1.0).contains_rect(last()), "{width}: {:?} outside {body:?}", last());
        let bar = h.app.viewport.layout.as_ref().unwrap().navigation;
        assert!(rect_of("viewport_status:card").unwrap().bottom() <= bar.top());
    }
}

#[test]
fn inspect_pick_card_accessibility_and_overhang_actions_accept_pointer_clicks() {
    for command in ["inspect.accessibility", "inspect.overhang"] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        open_inspect_card(&mut h, 900, 600, command, json!({}));
        if command == "inspect.overhang" {
            click_inspect_control(&mut h, "details:action:overhang_report");
            assert!(h.output.commands.iter().any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(text) if text.contains("angle_deg"))));
            h.frames(3);
        }
        click_inspect_control(&mut h, "details:action:direction_pick");
        h.frames(3);
        assert!(crate::viewport_details::pick::active(&h.app));
    }
}

#[test]
fn inspect_pick_places_browser_datums_on_the_selected_nested_copy() {
    use crate::viewport_details::pick;
    let mut h = Harness::new();
    h.app.home.open = false;
    let parent = h.app.run("component.create", json!({"name":"Assembly","grounded":false})).unwrap();
    let first = parent["occurrence"].as_u64().unwrap();
    let child = h.app.run("component.create", json!({"name":"Child","grounded":false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[10,0,0]},"name":"Rail"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base":"YZ","offset":5,"name":"Bed"})).unwrap();
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"component":parent["component"],"translate":[50,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("occurrence.move", json!({"occurrence":second,"axis":[0,0,1],"angle":"90 deg"})).unwrap();
    h.app.run("inspect.draft", json!({"angle":3})).unwrap();
    inspect_pick_start(&mut h);
    for name in ["Rail", "Bed"] {
        let row = solidcraft_engine::browser_find::construction_sel(h.app.session.doc.find_feature(name).unwrap());
        for (root, expected) in [(first, Vec3::X), (second, Vec3::Y)] {
            assert!(pick::browser_click(&mut h.app, Some(&row), Some(&[root, child])));
            let (at, dir) = pick::preview(&h.app).unwrap();
            assert!(dir.dist(expected) < 1e-8, "{name} {root}: {dir:?}");
            let placement = h.app.session.shown_occurrence_placement(&[root, child]).unwrap();
            let local = if name == "Rail" { Vec3::ZERO } else { Vec3::X * 5.0 };
            assert!(at.dist(solidcraft_engine::doc::apply_point(&placement.world, local)) < 1e-8);
        }
    }
}

#[test]
fn inspect_pick_uses_the_displayed_crossing_of_a_sectioned_cylinder() {
    use crate::ui_kit::{DetailEvent, DetailValue};
    use crate::viewport_details::pick;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.cylinder", json!({"base":[0,0,0],"height":20,"diameter":10,"axis":[0,0,1],"body_name":"Pin"})).unwrap();
    h.app.run("inspect.draft", json!({"angle":3})).unwrap();
    inspect_pick_start(&mut h);
    let owner = h.app.viewport_status.open_key.clone().unwrap();
    let pin = h.app.session.world_state().unwrap();
    let shape = &pin.body("Pin").unwrap().body;
    let index = (0..shape.face_count()).find(|&i| crate::dialogs::planar_face(&h.app.session, "Pin", i).is_none()).unwrap();
    let ray = (Vec3::new(20., 3., 10.), -Vec3::X);
    // The displayed mesh point is approximate. Both exact crossings are on the same face.
    let hit = |x| Hit::Face { body: "Pin".into(), index, point: Vec3::new(x, 3., 10.) };
    let normal_at = |h: &mut Harness, x| {
        assert!(pick::viewport_click(&mut h.app, Some(&hit(x)), ray));
        let event = DetailEvent::Change("pick_kind".into(), DetailValue::Choice { selected: 2, options: Vec::new() });
        crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, event);
        pick::preview(&h.app)
    };
    for cut in [false, true] {
        if cut {
            h.app.session.section.push(SectionPlane { id: 1, origin: Vec3::ZERO, normal: Vec3::X });
        }
        let (point, normal) = normal_at(&mut h, -3.99).unwrap();
        assert!(point.dist(Vec3::new(-4., 3., 10.)) < 1e-7);
        assert!(normal.dist(Vec3::new(-0.8, 0.6, 0.)) < 1e-7);
    }
    assert!(normal_at(&mut h, 3.99).is_none());
    // A cut between the triangle and the exact surface must not redirect
    // the pick to the distant crossing on the same cylindrical face.
    h.app.session.section[0].origin = Vec3::new(3.995, 0., 0.);
    assert!(normal_at(&mut h, 3.99).is_none());
}

#[test]
fn inspect_pick_select_other_uses_popup_ray_and_invalidates_on_vertex() {
    use crate::{select_other, viewport_details::pick};
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[0,0,0],"body_name":"Block"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.app.run("inspect.draft", json!({"angle":3})).unwrap();
    let original = h.app.session.analysis;
    let selected = vec![Sel::Body { name: "Block".into() }];
    h.app.session.selection = selected.clone();
    inspect_pick_start(&mut h);
    for (world, vertex) in [(Vec3::new(3., 6., 10.), false), (Vec3::new(10., 10., 10.), true)] {
        let proj = projection(&h.app, h.app.viewport.rect.unwrap());
        let at = proj.to_screen(world).unwrap();
        let rows = select_other::rows(&h.app, &proj, at);
        let i = rows
            .iter()
            .position(|row| match &row.sel {
                Sel::Vertex { .. } => vertex,
                Sel::Face { point, .. } => !vertex && point.dist(world) < 1e-3,
                _ => false,
            })
            .unwrap();
        assert!(select_other::open(&mut h.app, at, Default::default()));
        select_other::choose(&mut h.app, i, true, true).unwrap();
        assert_eq!(h.app.session.selection, selected);
        assert_eq!(h.app.session.analysis, original);
        if vertex {
            assert!(pick::preview(&h.app).is_none());
        } else {
            let (point, dir) = pick::preview(&h.app).unwrap();
            assert!(point.dist(world) < 1e-3 && dir.dist(Vec3::Z) < 1e-7);
        }
    }
}

#[test]
fn inspect_pick_blocks_box_and_lasso_through_release() {
    use crate::viewport_details::pick;
    for lasso in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"})).unwrap();
        h.call("ui.set", json!({"lassoSelect":lasso}));
        h.app.run("inspect.draft", json!({"angle":3})).unwrap();
        h.settle();
        let selected = vec![Sel::Body { name: "Block".into() }];
        h.app.session.selection = selected.clone();
        inspect_pick_start(&mut h);
        h.frames(3);
        let a = h.app.viewport.rect.unwrap().center() + vec2(80., 70.);
        let b = a + vec2(50., 40.);
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        h.frame_with(vec![egui::Event::PointerMoved(a)]);
        h.frame_with(vec![button(a, true)]);
        h.frame_with(vec![egui::Event::PointerMoved(b)]);
        assert!(h.app.viewport.boxsel.is_none() && h.app.viewport.boxsel_origin.is_none());
        // A gesture begun before the picker took over cannot commit on release either.
        h.app.viewport.boxsel_origin = Some(a);
        h.app.viewport.boxsel = Some(if lasso { BoxSel::lasso(&[a, pos2(b.x, a.y), b]) } else { BoxSel::from_drag(a, b) });
        h.frame_with(vec![button(b, false)]);
        assert!(h.app.viewport.boxsel.is_none() && h.app.viewport.boxsel_origin.is_none());
        assert!(pick::active(&h.app));
        assert_eq!(h.app.session.selection, selected);
    }
}
