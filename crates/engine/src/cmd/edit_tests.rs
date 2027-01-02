//! Edit Feature must replace the selections as well as the numerical definition; the selection
//! commands (`select.set`, `selection.get`).

use std::sync::Arc;

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::ids::ObjectId;
use solidcraft_geom::{MeshGeom, Vec3Geom};

use crate::{EngineError, Sel, Session};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The timeline folder `timeline.group` made, as its reply names it.
fn new_folder(s: &mut Session, params: Value) -> ObjectId {
    ObjectId::from_json(&run(s, "timeline.group", params)["group"]).unwrap()
}

#[test]
fn command_choices_check_the_argument_each_menu_row_represents() {
    use crate::cmd::state::{command_choice_checked, common_opacity};
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "cm"}));
    for (id, key, current, other) in [
        ("document.units", "units", json!("cm"), json!("mm")),
        ("layout.apply", "name", json!("Design"), json!("Other")),
        ("select.mode", "mode", json!("bodies"), json!("faces")),
        ("select.filter", "mode", json!("body"), json!("face")),
        ("view.tool", "tool", json!("pan"), json!("zoom")),
        ("view.visual_style", "style", json!("shaded"), json!("wireframe")),
        ("browser.opacity", "percent", json!(70), json!(100)),
    ] {
        let host = if id == "document.units" { &Value::Null } else { &current };
        for (choice, checked) in [(&current, true), (&other, false)] {
            let mut params = json!({});
            params[key] = choice.clone();
            assert_eq!(command_choice_checked(&s, id, &params, host), Some(checked), "{id}");
        }
    }
    for on in [true, false] {
        assert_eq!(command_choice_checked(&s, "view.ribbon_tabs_only", &json!({"on": !on}), &json!(on)), Some(on));
    }
    let opacity = std::sync::Arc::make_mut(&mut s.visibility.opacity);
    opacity.set_body("Block", 70);
    opacity.set_placement(&[3], 70);
    assert_eq!(common_opacity(&s, &["Block".into()], &[vec![3]]), Some(70));
    assert_eq!(common_opacity(&s, &["Block".into()], &[vec![4]]), None);
    assert_eq!(common_opacity(&s, &[], &[]), None);
}

#[test]
fn select_geometry_resolves_points_and_indices_without_changing_history() {
    use cad_values::Vec3;

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name":"Block", "corner":[20,30,40], "length":10, "width":10, "height":10}));
    let before = (s.doc.to_json(), s.undo.len());
    for (kind, point) in [("face", Vec3::new(25.0, 35.0, 50.0)), ("edge", Vec3::new(25.0, 30.0, 50.0))] {
        assert_eq!(run(&mut s, "select.set", json!({"items":[{"type":kind,"body":"Block","point":point}]}))["selected"], 1);
        let index = match &s.selection[0] {
            Sel::Face { index, point: actual, .. } | Sel::Edge { index, point: actual, .. } => {
                assert_eq!(*actual, point);
                *index
            }
            other => panic!("unexpected selection: {other:?}"),
        };
        let measured = s.measure_items(&s.selection);
        let (field, expected) = if kind == "face" { ("area_mm2", 100.0) } else { ("length_mm", 10.0) };
        assert!((measured["items"][0][field].as_f64().unwrap() - expected).abs() < 1e-9, "{measured}");
        run(&mut s, "select.set", json!({"items":[{"type":kind,"body":"Block","index":index}]}));
        let complete = serde_json::to_value(&s.selection[0]).unwrap();
        assert_eq!(complete["index"], index);
        let mut point_only = complete.clone();
        point_only.as_object_mut().unwrap().remove("index");
        run(&mut s, "select.set", json!({"items":[point_only]}));
        assert_eq!(serde_json::to_value(&s.selection[0]).unwrap(), complete);
    }
    assert_eq!((s.doc.to_json(), s.undo.len()), before);
}

#[test]
fn select_geometry_curved_picks_round_trip_and_add_without_duplicates() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"body_name":"Round", "radius":5, "height":10}));
    for (kind, point) in [("face", [3, 4, 5]), ("edge", [3, 4, 10])] {
        run(&mut s, "select.set", json!({"items":[{"type":kind,"body":"Round","point":point}]}));
        let index = serde_json::to_value(&s.selection[0]).unwrap()["index"].clone();
        run(&mut s, "select.set", json!({"items":[{"type":kind,"body":"Round","index":index}]}));
        let complete = serde_json::to_value(&s.selection[0]).unwrap();
        let pick: cad_values::Vec3 = serde_json::from_value(complete["point"].clone()).unwrap();
        assert!((pick.x.det_hypot(pick.y) - 5.0).abs() < 1e-6, "the inferred point lies on the cylinder: {complete}");
        let mut partial = complete.clone();
        partial.as_object_mut().unwrap().remove("index");
        run(&mut s, "select.set", json!({"items":[partial, complete],"add":true}));
        assert_eq!(s.selection.len(), 1);
        assert_eq!(serde_json::to_value(&s.selection[0]).unwrap(), complete);
        let measured = s.measure_items(&s.selection);
        assert!((measured["items"][0]["diameter"].as_f64().unwrap() - 10.0).abs() < 1e-6, "{measured}");
    }
}

/// An edge picked by its index is given the middle of its exact curve, and a point on the exact
/// curve between the display mesh's vertices picks it: a cylinder of radius 5 and height 10 has
/// its top rim on x² + y² = 25 at z = 10; 7° round is on the rim, where a chord of the display
/// mesh cuts inside it.
#[test]
fn select_edge_reads_the_exact_curve() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"body_name":"Round", "radius":5, "height":10}));
    let a = 7.0_f64.to_radians();
    run(&mut s, "select.set", json!({"items":[{"type":"edge","body":"Round","point":[5.0 * a.det_cos(), 5.0 * a.det_sin(), 10.0]}]}));
    let Some(Sel::Edge { index, .. }) = s.selection.first().cloned() else { panic!("no edge selected: {:?}", s.selection) };
    run(&mut s, "select.set", json!({"items":[{"type":"edge","body":"Round","index":index}]}));
    let Some(Sel::Edge { point, .. }) = s.selection.first().cloned() else { panic!("no edge selected: {:?}", s.selection) };
    assert!((point.x.det_hypot(point.y) - 5.0).abs() < 1e-9 && (point.z - 10.0).abs() < 1e-9, "on the rim: {point:?}");
}

#[test]
fn select_geometry_uses_the_placed_body_in_world_coordinates() {
    let mut s = Session::default();
    let created = run(&mut s, "component.create", json!({"name":"Part"}));
    run(&mut s, "solid.box", json!({"body_name":"Block", "length":2, "width":3, "height":4}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":created["occurrence"]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":second,"translate":[10,20,0],"axis":[0,0,1],"angle":"90 deg","capture":false}));
    let name = s.occurrence_placement(&[second]).unwrap().bodies[0].world.clone();
    for (kind, point) in [("face", [8.5, 21.0, 4.0]), ("edge", [8.5, 20.0, 4.0])] {
        run(&mut s, "select.set", json!({"items":[{"type":kind,"body":name,"point":point}]}));
        let complete = serde_json::to_value(&s.selection[0]).unwrap();
        assert_eq!(complete["body"], name);
        run(&mut s, "select.set", json!({"items":[{"type":kind,"body":name,"index":complete["index"]}]}));
        let inferred = serde_json::to_value(&s.selection[0]).unwrap();
        let pick: cad_values::Vec3 = serde_json::from_value(inferred["point"].clone()).unwrap();
        assert!((pick.z - 4.0).abs() < 1e-9 && (7.0..=10.0).contains(&pick.x) && (20.0..=22.0).contains(&pick.y), "{inferred}");
        assert!(s.execute("select.set", &json!({"items":[{"type":kind,"body":name,"point":[1,1,4]}]})).is_err());
        assert_eq!(serde_json::to_value(&s.selection[0]).unwrap(), inferred);
    }
}

#[test]
fn select_geometry_invalid_partial_picks_leave_selection_and_revision_unchanged() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name":"Block", "length":10, "width":10, "height":10}));
    run(&mut s, "select.set", json!({"items":[{"type":"body","name":"Block"}]}));
    let before = (s.selection.clone(), s.revision, s.undo.len());
    for kind in ["face", "edge"] {
        for fields in [
            json!({}),
            json!({"index":999999}),
            json!({"index":-1}),
            json!({"index":"0"}),
            json!({"point":[500,500,500]}),
            json!({"point":[1,2]}),
            json!({"point":[1e308,1e308,1e308]}),
        ] {
            let mut item = json!({"type":kind,"body":"Block"});
            item.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
            for add in [false, true] {
                let result = s.execute("select.set", &json!({"items":[{"type":"face","body":"Block","point":[5,5,10]},item],"add":add}));
                assert!(result.is_err(), "accepted {item}");
                assert_eq!((s.selection.clone(), s.revision, s.undo.len()), before, "{item}");
            }
        }
    }
    assert!(s.execute("select.set", &json!({"items":[{"type":"face","body":"Missing","point":[5,5,10]}]})).is_err());
    assert_eq!((s.selection, s.revision, s.undo.len()), before);
}

#[test]
fn history_playback_is_a_typed_display_request_without_history_edits() {
    let mut s = Session::default();
    let revision = s.revision;
    let undo = s.undo.len();
    for action in ["toggle", "play", "stop"] {
        assert_eq!(run(&mut s, "timeline.play", json!({"action": action})), json!({"action": action}));
    }
    assert_eq!(run(&mut s, "timeline.play", json!({})), json!({"action": "toggle"}));
    for action in [json!("pause"), json!(true), json!(1), json!([])] {
        assert!(s.execute("timeline.play", &json!({"action": action})).is_err());
    }
    assert_eq!(s.revision, revision);
    assert_eq!(s.undo.len(), undo);
    assert!(s.doc.marker.is_none());
    let description = run(&mut s, "engine.describe", json!({"command": "timeline.play"}));
    assert!(description["input"].is_object());
    assert!(description["output"].is_object());
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    assert!(s.execute("timeline.play", &json!({})).is_err());
}

/// `timeline.roll_to` takes a number of features or "end"; any other value is refused instead of
/// silently moving the marker to the end.
#[test]
fn roll_to_takes_a_number_or_end_and_refuses_anything_else() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 20, "operation": "join"}));
    for cmd in ["timeline.roll_to", "timeline.rollback"] {
        assert_eq!(run(&mut s, cmd, json!({"position": 1}))["marker"], 1);
        assert_eq!(run(&mut s, cmd, json!({"position": "end"}))["marker"], 2);
        assert_eq!(run(&mut s, cmd, json!({"position": "1"}))["marker"], 1, "a number in a string is still a number");
        assert_eq!(run(&mut s, cmd, json!({"position": "END"}))["marker"], 2);
        run(&mut s, cmd, json!({"position": 1}));
        for bad in [json!("start"), json!("first"), json!([1]), json!({"n": 1}), json!(true), json!("NaN")] {
            let e = s.execute(cmd, &json!({"position": bad})).unwrap_err().to_string();
            assert!(e.contains("`position` must be a number") && e.contains("\"end\""), "{bad}: {e}");
            assert_eq!(s.doc.marker, Some(1), "{bad}: the refused call left the marker where it was");
        }
        assert_eq!(run(&mut s, cmd, json!({}))["marker"], 2, "omitted: the end");
        // #4712: a negative position is refused (it rolled the whole timeline back), in the
        // name of the command asked for.
        run(&mut s, cmd, json!({"position": 1}));
        for neg in [json!(-1), json!("-1"), json!(-0.5)] {
            let e = s.execute(cmd, &json!({"position": neg})).unwrap_err().to_string();
            assert!(e.contains("negative") && e.contains(&format!("`{cmd}`")), "{neg}: {e}");
            assert_eq!(s.doc.marker, Some(1), "{neg}: the marker stays");
        }
        let e = s.execute(cmd, &json!({"position": "start"})).unwrap_err().to_string();
        assert!(e.contains(&format!("`{cmd}`")), "named as asked: {e}");
    }
}

/// #33913: a marker call that gives both `feature` and `position` is refused at every check
/// level, instead of reading `feature` and ignoring `position`. A `null` position is not given.
#[test]
fn marker_commands_refuse_feature_and_position_together() {
    for check in crate::schema::ParamCheck::ALL {
        let mut s = Session { param_check: check, ..Session::default() };
        for name in ["A", "B", "C"] {
            run(&mut s, "solid.box", json!({"name": name, "length": 10, "width": 10, "height": 10}));
        }
        for cmd in ["timeline.rollback", "timeline.roll_to"] {
            run(&mut s, cmd, json!({"position": 2}));
            for position in [json!(3), json!("end"), json!(-1), json!(true)] {
                let e = s.execute(cmd, &json!({"feature": "A", "position": position})).unwrap_err().to_string();
                assert!(e.contains("give `feature` or `position`, not both") && e.contains(cmd), "{check:?} {cmd} {position}: {e}");
                assert_eq!(s.doc.marker, Some(2), "{check:?} {cmd} {position}: the marker stays");
            }
            assert_eq!(run(&mut s, cmd, json!({"feature": "A"}))["marker"], 1, "{check:?} {cmd}");
            assert_eq!(run(&mut s, cmd, json!({"position": 2}))["marker"], 2, "{check:?} {cmd}");
            assert_eq!(run(&mut s, cmd, json!({"feature": "A", "position": null}))["marker"], 1, "{check:?} {cmd}: a null position");
        }
    }
}

/// The History bar's Back and Forward controls are click-only, so they carry no key. The same
/// steps are commands, which is what the shortcut editor binds: one feature at a time, staying at
/// either end of the history, and taking no parameters.
#[test]
fn history_steps_are_commands_moving_the_marker_one_feature() {
    let mut s = Session::default();
    for name in ["A", "B", "C"] {
        run(&mut s, "solid.box", json!({"name": name, "length": 10, "width": 10, "height": 10}));
    }
    // The end of the history is "no marker", not a position.
    run(&mut s, "timeline.roll_to", json!({}));
    assert_eq!(s.doc.features.len(), 3);
    assert!(s.doc.marker.is_none(), "a new design sits at the end of its history");

    assert_eq!(run(&mut s, "timeline.step_back", json!({}))["marker"], 2);
    assert_eq!(s.doc.marker, Some(2));
    assert_eq!(run(&mut s, "timeline.step_back", json!({}))["marker"], 1);
    assert_eq!(run(&mut s, "timeline.step_forward", json!({}))["marker"], 2);
    assert_eq!(run(&mut s, "timeline.step_forward", json!({}))["marker"], 3);
    assert!(s.doc.marker.is_none(), "stepping past the last feature is the end again");

    // Either end stays put instead of wrapping around.
    assert_eq!(run(&mut s, "timeline.step_forward", json!({}))["marker"], 3);
    assert!(s.doc.marker.is_none());
    for _ in 0..5 {
        run(&mut s, "timeline.step_back", json!({}));
    }
    assert_eq!(s.doc.marker, Some(0), "back stops at the first feature");
    assert_eq!(run(&mut s, "timeline.step_back", json!({}))["marker"], 0);
    assert_eq!(s.doc.marker, Some(0));

    // Both ends are reachable by key too. A keybinding cannot pass `position`, so `roll_to`'s
    // start needs a command of its own.
    run(&mut s, "timeline.roll_to_end", json!({}));
    assert!(s.doc.marker.is_none(), "roll_to_end builds the whole history");
    assert_eq!(run(&mut s, "timeline.roll_to_start", json!({}))["marker"], 0);
    assert_eq!(s.doc.marker, Some(0), "roll_to_start rolls every feature back");
    assert_eq!(run(&mut s, "timeline.roll_to_start", json!({}))["marker"], 0, "at the start it stays");
    assert_eq!(run(&mut s, "timeline.roll_to_end", json!({}))["marker"], 3);
    assert_eq!(run(&mut s, "timeline.roll_to_end", json!({}))["marker"], 3, "at the end it stays");

    // A step clears the selection, as the marker commands do.
    let id = s.doc.features[0].id;
    assert_eq!(run(&mut s, "select.set", json!({"items": [{"type": "feature", "id": id}]}))["selected"], 1);
    run(&mut s, "timeline.step_forward", json!({}));
    assert!(s.selection.is_empty(), "a step clears the selection");

    // They are registry commands, which is what makes them bindable and searchable.
    for id in ["timeline.step_back", "timeline.step_forward", "timeline.roll_to_start", "timeline.roll_to_end"] {
        let spec = crate::find_command(id).unwrap_or_else(|| panic!("{id} is a command"));
        assert!(spec.undoable, "{id} is an undoable marker move, as roll_to is");
    }

    // No parameters: a position is refused, not silently ignored.
    let mut strict = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
    run(&mut strict, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let e = strict.execute("timeline.step_back", &json!({"position": 1})).unwrap_err().to_string();
    assert!(e.contains("timeline.step_back"), "named as asked: {e}");
    assert!(strict.doc.marker.is_none(), "the refused call changed nothing");
}

/// #33710: a marker command that moves nothing adds no undo step, so what Undo took back can still
/// be redone. It used to end the redo history even when the marker stayed where it was.
#[test]
fn a_marker_move_that_changes_nothing_keeps_redo() {
    let marker_commands = [
        ("timeline.roll_to", json!({})),
        ("timeline.roll_to", json!({"position": 1})),
        ("timeline.rollback", json!({})),
        ("timeline.step_forward", json!({})),
        ("timeline.step_back", json!({})),
        ("timeline.roll_to_start", json!({})),
        ("timeline.roll_to_end", json!({})),
    ];
    for (cmd, params) in marker_commands {
        let mut s = Session::default();
        for _ in 0..2 {
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        }
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        // An empty history has one marker place, the end, so every one of these stays put.
        let (undo, redo) = (s.undo.len(), s.redo.len());
        run(&mut s, cmd, params.clone());
        assert_eq!((s.undo.len(), s.redo.len()), (undo, redo), "{cmd} {params}: a marker that stays adds no step and keeps Redo");
        run(&mut s, "edit.redo", json!({}));
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.features.len(), 2, "{cmd} {params}: both undone boxes come back");
    }

    // One undo of two: the marker is at the end, so the commands that name the end stay put too.
    for (cmd, params) in [
        ("timeline.roll_to", json!({"position": 1})),
        ("timeline.roll_to", json!({"position": "end"})),
        ("timeline.step_forward", json!({})),
        ("timeline.roll_to_end", json!({})),
    ] {
        let mut s = Session::default();
        for _ in 0..2 {
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        }
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, cmd, params.clone());
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.features.len(), 2, "{cmd} {params}: the undone box comes back");
    }

    // A move that does move the marker is still an undoable step of its own.
    let mut s = Session::default();
    for _ in 0..2 {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    }
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    assert_eq!(s.doc.marker, Some(1));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.marker.is_none(), "undo puts the marker back at the end");
}

/// #7077: Repeat Last Command is a command (its key can change, command search finds it), but
/// only the app has a tool to start, so a script's call is refused and changes nothing.
#[test]
fn repeat_is_refused_outside_the_app_and_changes_nothing() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let (doc, undo) = (s.doc.to_json(), s.undo.len());
    let e = s.execute("edit.repeat", &json!({})).unwrap_err().to_string();
    assert!(e.contains("in the app"), "{e}");
    assert_eq!((s.doc.to_json(), s.undo.len()), (doc, undo));
    let spec = crate::find_command("edit.repeat").unwrap();
    assert_eq!((spec.shortcut, spec.tab, spec.undoable), (Some("Shift+R"), "", false));
}

#[test]
fn creating_after_deleting_future_features_keeps_the_new_feature_active() {
    let mut s = Session::default();
    for (name, corner, size) in [("Base", [0, 0, 0], 10), ("Later1", [20, 0, 0], 2), ("Later2", [40, 0, 0], 3)] {
        run(&mut s, "solid.box", json!({"name": name, "corner": corner, "length": size, "width": size, "height": size, "operation": "new"}));
    }

    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    run(&mut s, "solid.box", json!({"name": "Inserted", "corner": [60, 0, 0], "length": 4, "width": 4, "height": 4, "operation": "new"}));
    assert_eq!(s.doc.features.iter().map(|feature| feature.name.as_str()).collect::<Vec<_>>(), ["Base", "Inserted", "Later1", "Later2"]);
    assert_eq!(s.doc.marker, Some(2), "with later features, the new feature is inserted at the cursor");

    run(&mut s, "timeline.delete", json!({"features": ["Later1", "Later2"]}));
    assert_eq!(s.doc.features.len(), 2);
    assert_eq!(s.doc.marker, Some(2), "the cursor is at the end after deleting all later features");

    run(&mut s, "solid.box", json!({"name": "Appended", "corner": [80, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"}));

    assert_eq!(s.doc.features.iter().map(|feature| feature.name.as_str()).collect::<Vec<_>>(), ["Base", "Inserted", "Appended"]);
    assert_eq!(s.doc.marker, Some(3), "the new feature advances the cursor to the end");
    assert_eq!(s.model.state().bodies.len(), 3, "the appended feature is evaluated, not left in the future");
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 1189.0).abs() < 1e-6, "{volume}");
}

#[test]
fn g2_fillet_survives_edit_undo_and_reopen() {
    use solidcraft_doc::{Document, FeatureKind, FilletStyle};
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Base"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 2, "type": "g2", "name": "Smooth"}));
    assert!(matches!(&s.doc.find_feature("Smooth").unwrap().kind, FeatureKind::Fillet { style: FilletStyle::Curvature, .. }));
    let before = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    run(&mut s, "timeline.edit", json!({"feature": "Smooth", "set": {"radius": "3"}}));
    let after = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!(after < before);
    run(&mut s, "edit.undo", json!({}));
    let undo = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((undo - before).abs() < 1e-6);
    run(&mut s, "edit.redo", json!({}));
    let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!(matches!(&reopened.doc.find_feature("Smooth").unwrap().kind, FeatureKind::Fillet { style: FilletStyle::Curvature, .. }));
    let volume = run(&mut reopened, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - after).abs() < 1e-6);
    assert!(s.execute("solid.fillet", &json!({"edges": [[0, 0, 10]], "radius": 2, "type": "curvature", "fit": "reduce"})).is_err());
}

#[test]
fn redefining_a_fillet_as_g2_on_sloped_ends_survives_undo_and_reopen() {
    use solidcraft_doc::{Document, FeatureKind, FilletStyle};
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [30, 20], [10, 20]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 20]], "radius": 5, "name": "Fillet1"}));
    let original = s.doc.clone();
    let id = s.doc.find_feature("Fillet1").unwrap().id;
    // #2708: changing an existing constant fillet to Curvature (G2) in Edit Feature.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": id, "command": "solid.fillet", "params": {"edges": [[20, 0, 20]], "radius": "5", "type": "curvature"}}),
    );
    let f = s.doc.find_feature("Fillet1").unwrap();
    assert_eq!(f.id, id);
    assert!(matches!(&f.kind, FeatureKind::Fillet { style: FilletStyle::Curvature, .. }));
    // Integrated on the exact faces: a mesh's volume is also wrong where the mesher leaves a face
    // out.
    let volume = |s: &Session| {
        let bodies = &s.model.state().bodies;
        assert_eq!(bodies.len(), 1);
        solidcraft_kernel::measure(&bodies.first().unwrap().body).unwrap().volume
    };
    // The block is a trapezoid of parallel sides 40 and 20, 20 apart and 20 thick: 12000. At y in
    // from the picked edge it is 40 - y long, so the round takes off 40 A - M, its section's area A
    // and first moment M = ∫y dA. The curvature section at its equal-area thumbweight has
    // A = (1 - pi/4) r² at the square corner and M = 0.0474559669443 r³ (Green's theorem on the
    // section).
    let expected = |r: f64| 12000.0 - 40.0 * (1.0 - std::f64::consts::FRAC_PI_4) * r.det_powi(2) + 0.0474559669443 * r.det_powi(3);
    let actual = volume(&s);
    assert!((actual - expected(5.0)).abs() < 1e-8 * 12000.0, "{actual} vs {}", expected(5.0));
    let edited = s.doc.clone();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, original);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc, edited);
    let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!((volume(&reopened) - expected(5.0)).abs() < 1e-8 * 12000.0);
    run(&mut reopened, "timeline.edit", json!({"feature": id, "set": {"radius": "3"}}));
    assert!((volume(&reopened) - expected(3.0)).abs() < 1e-8 * 12000.0);
    let before = reopened.doc.clone();
    assert!(
        reopened
            .execute(
                "timeline.redefine",
                &json!({"feature": id, "command": "solid.fillet", "params": {"edges": [[20, 0, 20]], "radius": 100, "type": "curvature"}})
            )
            .is_err()
    );
    assert_eq!(reopened.doc, before);
    assert!((volume(&reopened) - expected(3.0)).abs() < 1e-8 * 12000.0);
}

/// A session that keeps failed features (#34504, Allow acceptance of failed features) keeps an
/// edit that makes a fillet fail, with the fillet in its failed state, as one undo step; off, the
/// edit is refused.
#[test]
fn a_session_that_keeps_failed_features_keeps_an_edit_that_fails() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    let id = run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 20]], "radius": 2, "name": "Round"}))["feature"].as_u64().unwrap();
    let edit = json!({"feature": id, "command": "solid.fillet", "params": {"edges": [[20, 0, 20]], "radius": 100}});
    let before = s.doc.clone();
    assert!(s.execute("timeline.redefine", &edit).is_err());
    assert_eq!(s.doc, before);
    s.set_keep_failed_features(true);
    let reply = run(&mut s, "timeline.redefine", edit);
    let error = reply["error"].as_str().map(str::to_string);
    assert!(error.is_some(), "{reply}");
    assert_eq!(s.model.result(id).and_then(|r| r.error.clone()), error);
    assert_ne!(s.doc, before, "the edit is kept");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, before);
}

/// #42977: `timeline.redefine` names the later features its edit makes fail, as `timeline.edit` does
/// with the same change. A plate hollowed to a 3 mm wall has no room for it at 2 mm high; the body
/// beside it is not touched. An edit that breaks nothing says nothing, nor one after which the hollow
/// still fails or works again.
#[test]
fn redefine_names_the_later_features_it_makes_fail() {
    let mut s = Session::default();
    let plate = |height: f64| json!({"length": 40, "width": 30, "height": height, "body_name": "Plate"});
    let mut base = plate(20.0);
    base["name"] = json!("Base");
    run(&mut s, "solid.box", base);
    let hollow = run(&mut s, "solid.shell", json!({"faces": [[20, 15, 20]], "thickness": 3, "name": "Hollow"}))["feature"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "name": "Beside", "body_name": "Other"}));

    let edited = run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"height": "2"}}));
    assert_eq!(edited["failing"][0]["feature"], "Hollow", "{edited}");
    run(&mut s, "edit.undo", json!({}));

    let mut redefine = |height: f64| {
        let reply = run(&mut s, "timeline.redefine", json!({"feature": "Base", "command": "solid.box", "params": plate(height)}));
        (reply, s.model.result(hollow).and_then(|r| r.error.clone()))
    };
    let (reply, error) = redefine(25.0);
    assert!(error.is_none() && reply.get("failing").is_none(), "nothing breaks: {reply}");
    let (reply, error) = redefine(2.0);
    assert_eq!(reply["failing"], json!([{"feature": "Hollow", "error": error.unwrap()}]), "{reply}");
    assert_eq!(reply["failing"], edited["failing"], "as timeline.edit says it");
    let (reply, error) = redefine(1.5);
    assert!(error.is_some() && reply.get("failing").is_none(), "it failed before: {reply}");
    let (reply, error) = redefine(20.0);
    assert!(error.is_none() && reply.get("failing").is_none(), "it works again: {reply}");
    assert_eq!(redefine(2.0).0["failing"], edited["failing"], "and fails again");
}

/// #42977, the design of the issue: an end plate does not fit its post once the post's tube goes from
/// 40 x 40 to 50 x 50. Both commands say so, in the same words.
#[test]
fn redefining_a_frame_names_the_end_plate_that_no_longer_fits() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Post"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 300]], "ids": ["p"]}));
    run(&mut s, "sketch.finish", json!({}));
    let member = |side: u32| {
        let profile = json!({"kind": "rect_tube", "width": side, "height": side, "wall": 3});
        json!({"sketch": "Post", "lines": ["p"], "profile": profile, "body_name": "P"})
    };
    let mut frame = member(40);
    frame["name"] = json!("Frame");
    run(&mut s, "frame.member", frame);
    let end = json!({"face": [18.580127840328725, 300.0, 12.580127840328723], "body": "P", "index": 3});
    run(&mut s, "frame.end_plate", json!({"faces": [end], "direction": "outward", "name": "Plates"}));
    let edited = run(&mut s, "timeline.edit", json!({"feature": "Frame", "set": {"profile.profile.width": "50", "profile.profile.height": "50"}}));
    run(&mut s, "edit.undo", json!({}));
    let reply = run(&mut s, "timeline.redefine", json!({"feature": "Frame", "command": "frame.member", "params": member(50)}));
    assert_eq!(reply["failing"].as_array().map(Vec::len), Some(1), "{reply}");
    assert_eq!(reply["failing"][0]["feature"], "Plates", "{reply}");
    assert_eq!(reply["failing"], edited["failing"], "{reply}");
}

/// #42977: a session that keeps failed features says why the edited feature fails in `error`, and does
/// not name it among the later features the edit breaks.
#[test]
fn redefine_that_keeps_the_edited_feature_failing_names_only_later_features() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "name": "Pin", "body_name": "Pin"}));
    run(&mut s, "solid.fillet", json!({"edges": [[102.5, 0, 5]], "radius": 1, "name": "Round"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 20]], "radius": 2, "name": "Last"}));
    s.set_keep_failed_features(true);
    let reply =
        run(&mut s, "timeline.redefine", json!({"feature": "Round", "command": "solid.fillet", "params": {"edges": [[102.5, 0, 5]], "radius": 100}}));
    assert!(reply["error"].is_string() && reply.get("failing").is_none(), "{reply}");
}

#[test]
fn redefining_a_blend_replaces_persistent_edge_selection_and_survives_resize() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Base"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 20]], "radius": 2, "name": "Round"}));
    let round_id = s.doc.find_feature("Round").unwrap().id;
    let body_name = s.model.state().bodies[0].name.clone();
    s.doc_mut().feature_mut(round_id).unwrap().participants = vec![body_name];
    s.refresh();
    let old = s.doc.find_feature("Round").unwrap().clone();
    let before = (*s.doc).clone();
    run(&mut s, "timeline.redefine", json!({"feature": "Round", "command": "solid.fillet", "params": {"edges": [[0, 15, 20]], "radius": 2}}));
    let edited = s.doc.find_feature("Round").unwrap().clone();
    assert_eq!(edited.id, old.id);
    assert_eq!(edited.param_names, old.param_names);
    assert_eq!(edited.participants, old.participants);
    assert_ne!(edited.edge_names, old.edge_names, "the new edge must be the reference used on recompute");
    assert_ne!(edited.edge_refs, old.edge_refs);
    assert_eq!(s.doc.next_id, before.next_id, "temporary definitions must not consume feature ids");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(*s.doc, before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.find_feature("Round").unwrap().edge_names, edited.edge_names);
    run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"length": "60", "height": "25"}}));
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let expected = 60.0 * 30.0 * 25.0 - (4.0 - std::f64::consts::PI) * 30.0;
    assert!((volume - expected).abs() < expected * 1e-4, "{volume} != {expected}");
    assert!(s.model.result(old.id).unwrap().warning.is_none());
}

/// A redefined fillet is built only at its place: its constructor makes the feature without
/// building a temporary copy (`Session::construct_only`). A radius that is too large is still
/// refused, by that build, with the kernel's code and the largest radius that fits, as the
/// constructor's own build gave it before, and the design is left as it was; one that fits
/// builds the round it should.
#[test]
fn a_redefined_fillet_keeps_its_refusal_and_its_result() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 30, "name": "Post"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 30]], "radius": 2, "name": "Round"}));
    let before = (*s.doc).clone();
    let err = s
        .execute("timeline.redefine", &json!({"feature": "Round", "command": "solid.fillet", "params": {"edges": [[20, 0, 30]], "radius": 25}}))
        .unwrap_err();
    assert!(err.error_code().is_some(), "the refusal keeps the kernel call's code: {err:?}");
    assert!(err.largest_fit().is_some(), "the refusal names the largest radius that fits: {err}");
    assert_eq!(*s.doc, before, "a refused edit changes nothing");
    let reply =
        run(&mut s, "timeline.redefine", json!({"feature": "Round", "command": "solid.fillet", "params": {"edges": [[20, 0, 30]], "radius": 5}}));
    assert_eq!(reply["recomputed"].as_u64(), Some(1), "the round, built once and reported: {reply}");
    assert!(reply["warning"].is_null(), "{reply}");
    assert_eq!(s.doc.next_id, before.next_id, "temporary definitions must not consume feature ids");
    // The rim's round takes the ring outside a quarter circle of radius 5 off the corner: its
    // area r²(1 - π/4), its centroid r/(6(1 - π/4)) out from the round's centre line (Pappus).
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let (big, r) = (20.0_f64, 5.0_f64);
    let area = r * r * (1.0 - std::f64::consts::FRAC_PI_4);
    let centroid = big - r + r / (6.0 * (1.0 - std::f64::consts::FRAC_PI_4));
    let expected = std::f64::consts::PI * big * big * 30.0 - 2.0 * std::f64::consts::PI * centroid * area;
    assert!((volume - expected).abs() < expected * 1e-5, "{volume} != {expected}");
}

/// A fillet edited with the history marker rolled back to it, as a window's edit does, is checked
/// by one build of the round at its place: a radius that does not fit is refused with its code,
/// and one that fits is reported as built, the feature staying behind the marker until it moves.
#[test]
fn a_fillet_redefined_behind_the_marker_is_checked_at_its_place() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 30, "name": "Post"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 30]], "radius": 2, "name": "Round"}));
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    let before = (*s.doc).clone();
    let err = s
        .execute("timeline.redefine", &json!({"feature": "Round", "command": "solid.fillet", "params": {"edges": [[20, 0, 30]], "radius": 25}}))
        .unwrap_err();
    assert!(err.error_code().is_some() && err.largest_fit().is_some(), "{err:?}");
    assert_eq!(*s.doc, before, "a refused edit changes nothing");
    let reply =
        run(&mut s, "timeline.redefine", json!({"feature": "Round", "command": "solid.fillet", "params": {"edges": [[20, 0, 30]], "radius": 5}}));
    assert_eq!((reply["rolled_back"].as_bool(), reply["recomputed"].as_u64()), (Some(true), Some(1)), "{reply}");
    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    assert_eq!(s.model.last_recomputed, 0, "moving the marker past it takes the round its edit built");
}

/// A redefine computes the features after the edited one once: its trial's results are kept
/// for the session's own evaluation, though the cache holds only the last state (a large
/// design's). The reply reports that one rebuild (#5694): a session that had to compute the
/// features again would count them twice.
#[test]
fn redefining_computes_the_later_features_once() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "name": "Base"}));
    for x in [30, 40, 50] {
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [x, 0, 0]}));
    }
    *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
    let reply =
        run(&mut s, "timeline.redefine", json!({"feature": "Base", "command": "solid.box", "params": {"length": 25, "width": 10, "height": 5}}));
    assert_eq!((reply["recomputed"].as_u64(), reply["restored"].as_u64()), (Some(4), Some(0)), "{reply}");
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - (25.0 * 10.0 * 5.0 + 3.0 * 125.0)).abs() < 1e-6, "{volume}");
}

/// Undo and redo of an edit in the middle of the timeline take the results the features had at
/// that step, though the evaluation cache kept none of them (a large design's cache holds about
/// one state, emptied here): no feature is evaluated again, and the model is the one evaluated afresh. Only the
/// newest steps keep their evaluation.
#[test]
fn undoing_a_mid_timeline_edit_takes_the_results_the_features_had() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 5, "name": "Base"}));
    for (k, x) in [5, 20, 35, 50].into_iter().enumerate() {
        run(&mut s, "solid.box", json!({"corner": [x, 5, 5], "length": 5, "width": 5, "height": 5, "operation": "join", "name": format!("Boss{k}")}));
    }
    run(&mut s, "solid.box", json!({"corner": [-1, 8, -1], "length": 70, "width": 2, "height": 3, "operation": "cut", "name": "Slot"}));
    let measure = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let whole = measure(&mut s);
    *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
    run(&mut s, "timeline.suppress", json!({"feature": "Boss1", "suppressed": true}));
    assert!(s.model.last_recomputed > 0, "the edit evaluates the features after it");
    let suppressed = measure(&mut s);
    assert!((whole - suppressed - 125.0).abs() < 1e-6, "{whole} {suppressed}");
    *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.model.last_recomputed, 0, "undo evaluates nothing: {:?}", s.model.results);
    assert_eq!(s.model.primed_count(), 0, "the step's evaluation is offered only while undo runs");
    assert!((measure(&mut s) - whole).abs() < 1e-9);
    let mut fresh = Session::new((*s.doc).clone());
    fresh.refresh();
    let shown = |s: &Session| {
        s.model.results.iter().map(|r| (r.id, r.error.clone(), r.state.bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>())).collect::<Vec<_>>()
    };
    assert_eq!(shown(&s), shown(&fresh));
    *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.model.last_recomputed, 0, "redo evaluates nothing");
    assert!((measure(&mut s) - suppressed).abs() < 1e-9);
    // Older steps let theirs go: at most `STEP_EVALUATIONS` undo steps keep one.
    for k in 2..4 {
        run(&mut s, "timeline.suppress", json!({"feature": format!("Boss{k}"), "suppressed": true}));
    }
    let kept = s.undo.iter().filter(|step| step.evaluated.is_some()).count();
    assert_eq!(kept, 2, "{} steps", s.undo.len());
    assert!(s.undo.iter().rev().take(2).all(|step| step.evaluated.is_some()), "the newest steps keep theirs");
}

/// #5694: the reply reports what the redefine rebuilt — the edited feature and the features
/// after it — not the session's reuse of the trial's own results, which read as "nothing was
/// rebuilt" and did not match what the same change reports through `timeline.edit`.
#[test]
fn redefining_reports_the_features_it_rebuilt() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "center": [0, 0, 10], "name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": 6, "depth": 12, "name": "H"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "center": [30, 0, 2.5], "operation": "new", "name": "Other"}));
    let reply = run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "H", "command": "solid.hole",
               "params": {"position": [0, 0, 20], "type": "counterbore", "diameter": 6, "depth": 12, "cb_diameter": 10, "cb_depth": 4}}),
    );
    assert_eq!((reply["recomputed"].as_u64(), reply["restored"].as_u64()), (Some(2), Some(0)), "{reply}");
}

#[test]
fn redefining_preserves_body_names_participants_and_marker_without_temporary_features() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "name": "Base", "body_name": "Housing"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [30, 0, 0], "name": "Other"}));
    let id = s.doc.find_feature("Base").unwrap().id;
    run(&mut s, "timeline.rollback", json!({"position": 1}));
    let before = s.doc.feature(id).unwrap().clone();
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.box", "params": {"length": 25, "width": 10, "height": 5}}));
    let after = s.doc.feature(id).unwrap();
    assert_eq!(s.doc.features.len(), 2);
    assert_eq!(s.doc.marker, Some(1));
    assert_eq!(after.body_names, before.body_names);
    assert_eq!(after.participants, before.participants);
    assert_eq!(after.param_names, before.param_names);
    assert_eq!(after.name, before.name);
    assert!(s.model.state().body("Housing").is_some());
}

#[test]
fn failed_or_non_feature_redefinitions_leave_session_and_history_intact() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    s.selection = vec![Sel::Feature { id: s.doc.find_feature("Base").unwrap().id }];
    let doc = s.doc.clone();
    let sketch = s.active_sketch;
    let selection = s.selection.clone();
    let undo = s.undo.len();
    for (command, params) in [
        ("solid.cylinder", json!({"radius": 5, "height": 10})),
        ("solid.box", json!({"length": "unknown_parameter", "width": 10, "height": 5})),
        ("file.export", json!({"path": "should-not-be-created.step"})),
        ("edit.undo", json!({})),
    ] {
        assert!(s.execute("timeline.redefine", &json!({"feature": "Base", "command": command, "params": params})).is_err());
        assert_eq!(*s.doc, *doc, "{command}");
        assert_eq!(s.active_sketch, sketch, "{command}");
        assert_eq!(s.selection, selection, "{command}");
        assert_eq!(s.undo.len(), undo, "{command}");
    }
}

#[test]
fn redefining_an_extrude_names_new_optional_inputs() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "name": "Pad"}));
    let distance = s.doc.find_feature("Pad").unwrap().param_names[0].clone();
    run(&mut s, "timeline.redefine", json!({"feature": "Pad", "command": "solid.extrude", "params": {"distance": 5, "start_offset": 2}}));
    let f = s.doc.find_feature("Pad").unwrap();
    assert_eq!(f.param_names.len(), f.kind.inputs().len());
    assert_eq!(f.param_names[0], distance);
    assert!(f.param_names.iter().all(|name| !name.is_empty()));
    assert_eq!(s.doc.features.len(), 2);
    let offset = s.doc.find_feature("Pad").unwrap().param_names.last().unwrap().clone();
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Pad", "command": "solid.extrude", "params": {"distance": 5, "distance2": 2, "start_offset": 2}}),
    );
    let f = s.doc.find_feature("Pad").unwrap();
    let inputs = f.kind.inputs();
    let offset_index = inputs.iter().position(|(label, _, _)| *label == "Start offset").unwrap();
    assert_eq!(f.param_names[offset_index], offset, "adding Distance 2 must not steal the offset dimension's parameter name");
    let distance2_index = inputs.iter().position(|(label, _, _)| *label == "Distance 2").unwrap();
    assert_ne!(f.param_names[distance2_index], offset);
}

#[test]
fn redefining_a_shell_replaces_persistent_face_selection() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Base"}));
    run(&mut s, "solid.shell", json!({"faces": [[20, 15, 20]], "thickness": 2, "name": "Hollow"}));
    let before = s.doc.find_feature("Hollow").unwrap().face_names.clone();
    assert!(!before.is_empty());
    run(&mut s, "timeline.redefine", json!({"feature": "Hollow", "command": "solid.shell", "params": {"faces": [[20, 15, 0]], "thickness": 2}}));
    let after = s.doc.find_feature("Hollow").unwrap().face_names.clone();
    assert!(!after.is_empty());
    assert_ne!(before, after);
    run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"height": "30"}}));
    let id = s.doc.find_feature("Hollow").unwrap().id;
    assert!(s.model.result(id).unwrap().error.is_none());
    assert!(s.model.result(id).unwrap().warning.is_none());
    assert_eq!(s.doc.find_feature("Hollow").unwrap().face_names, after);
}

#[test]
fn redefine_rejects_sheet_exports_before_they_touch_any_files() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"name": "Plate"}));
    let doc = s.doc.clone();
    let base = std::env::temp_dir().join(format!("solidcraft-redefine-export-{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    for command in ["sheet.export_dxf", "sheet.export_bend_table"] {
        for existing in [false, true] {
            let path = base.join(format!("{}-{existing}.out", command.replace('.', "-")));
            if existing {
                std::fs::write(&path, b"original file").unwrap();
            } else if path.exists() {
                std::fs::remove_file(&path).unwrap();
            }
            let error = s.execute("timeline.redefine", &json!({"feature": "Plate", "command": command, "params": {"path": path}})).unwrap_err();
            assert!(error.to_string().contains("does not make a feature"), "{error}");
            assert_eq!(*s.doc, *doc);
            if existing {
                assert_eq!(std::fs::read(&path).unwrap(), b"original file");
                std::fs::remove_file(&path).unwrap();
            } else {
                assert!(!path.exists(), "{command} must not create a file before refusing the edit");
            }
        }
    }
    for command in ["sheet.manage_rules", "sheet.rules", "sheet.flat_pattern", "parameters.list", "plastic.manage_rules"] {
        let error = s.execute("timeline.redefine", &json!({"feature": "Plate", "command": command, "params": {"name": "unexpected"}})).unwrap_err();
        assert!(error.to_string().contains("does not make a feature"), "{error}");
        assert_eq!(*s.doc, *doc);
    }
    std::fs::remove_dir(&base).unwrap();
}

#[test]
fn redefine_keeps_allocator_above_component_and_occurrence_ids() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [10, 0, 0], "body_name": "Tool"}));
    run(&mut s, "solid.combine", json!({"target": "Base", "tools": ["Tool"], "name": "Join"}));
    let original = s.doc.clone();
    let original_feature = s.doc.find_feature("Join").unwrap().id;
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Join", "command": "solid.combine", "params": {"target": "Base", "tools": ["Tool"], "new_component": true, "component_name": "Merged"}}),
    );
    let destination = s.doc.find_component("Merged").unwrap();
    assert_eq!(s.model.state().body("Base").unwrap().component, destination);
    assert_eq!(s.doc.find_feature("Join").unwrap().id, original_feature);
    let combine_index = s.doc.feature_index(original_feature).unwrap();
    assert!(
        matches!(&s.doc.features[combine_index + 1].kind, solidcraft_doc::FeatureKind::BodyTransfer { bodies, to, .. } if bodies == &["Base"] && *to == destination)
    );
    assert!((solidcraft_kernel::measure(&s.world_state().unwrap().body("Base").unwrap().body).unwrap().volume - 6000.0).abs() < 1e-6);
    assert_eq!(s.world_state().unwrap().bodies.len(), 1);
    run(&mut s, "timeline.rollback", json!({"position":combine_index + 1}));
    assert_eq!(s.world_state().unwrap().body("Base").unwrap().component, 0, "the result transfers only AFTER Combine");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(*s.doc, *original);
    run(&mut s, "edit.redo", json!({}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(reopened.world_state().unwrap().body("Base").unwrap().component, destination);
    assert!((solidcraft_kernel::measure(&reopened.world_state().unwrap().body("Base").unwrap().body).unwrap().volume - 6000.0).abs() < 1e-6);
    let max_id =
        s.doc.components.iter().map(|c| c.id).chain(s.doc.occurrences.iter().map(|o| o.id)).chain(s.doc.features.iter().map(|f| f.id)).max().unwrap();
    assert!(s.doc.next_id > max_id);
    run(&mut s, "component.create", json!({"name": "Next", "parent": 0}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2}));
    let ids: Vec<u64> =
        s.doc.components.iter().map(|c| c.id).chain(s.doc.occurrences.iter().map(|o| o.id)).chain(s.doc.features.iter().map(|f| f.id)).collect();
    let unique: std::collections::BTreeSet<u64> = ids.iter().copied().collect();
    assert_eq!(ids.len(), unique.len(), "feature, component and occurrence ids must remain unique: {ids:?}");
}

#[test]
fn redefine_names_the_edit_and_the_transfer_that_needs_the_missing_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 20, "body_name": "Stock"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [45, -5], "p1": [55, 45]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"name": "Divide", "sketch": "Slot", "distance": 30, "operation": "cut"}));
    run(&mut s, "component.create", json!({"name": "Parts", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Stock (1)"], "component": "Parts"}));

    // A shallower cut leaves one body, so the transfer loses its second piece.
    let edit = json!({"feature": "Divide", "command": "solid.extrude", "params": {"sketch": "Slot", "distance": 10, "operation": "cut"}});
    let before = s.doc.clone();
    let error = s.execute("timeline.redefine", &edit).unwrap_err().to_string();
    for detail in ["Divide", "Stock (1)", "BodyTransfer1", "Suppress or delete"] {
        assert!(error.contains(detail), "{error}");
    }
    assert_eq!(*s.doc, *before);

    run(&mut s, "timeline.suppress", json!({"feature": "BodyTransfer1"}));
    run(&mut s, "timeline.redefine", edit);
    assert_eq!(s.model.state().bodies.len(), 1);
}

#[test]
fn redefine_cannot_publish_a_second_transfer_that_breaks_existing_ownership() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Base"}));
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[1,0,0],"body_name":"Tool"}));
    run(&mut s, "solid.combine", json!({"target":"Base","tools":["Tool"],"name":"Join","new_component":true,"component_name":"Original"}));
    let full = s.doc.to_json();
    let join_index = s.doc.features.iter().position(|feature| feature.name == "Join").unwrap();
    for marker in [None, Some(join_index), Some(join_index + 1)] {
        let mut s = Session::new(solidcraft_doc::Document::from_json(&full).unwrap());
        s.doc_mut().marker = marker;
        s.refresh();
        let before = s.doc.to_json();
        let pending = s.pending_moves.clone();
        let error = s.execute("timeline.redefine", &json!({"feature":"Join","command":"solid.combine","params":{"target":"Base","tools":["Tool"],"new_component":true,"component_name":"Duplicate"}})).unwrap_err();
        assert!(error.to_string().contains("transfer source component"), "marker {marker:?}: {error}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.pending_moves, pending);
    }
    let reopened = Session::new(solidcraft_doc::Document::from_json(&full).unwrap());
    assert_eq!(reopened.world_state().unwrap().body("Base").unwrap().component, reopened.doc.find_component("Original").unwrap());
    assert!(reopened.doc.features.iter().all(|feature| reopened.model.result(feature.id).is_some_and(|result| result.error.is_none())));
}

#[test]
fn redefine_maps_placement_inputs_in_the_feature_owner_frame() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "name": "RootBox", "body_name": "RootBody"}));
    let owner = run(&mut s, "component.create", json!({"name": "Owner", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [10, 0, 0], "name": "OwnedBox", "body_name": "OwnedBody"}));
    run(&mut s, "solid.fillet", json!({"edges": [[12, 0, 4]], "radius": 0.5, "body": "OwnedBody", "name": "OwnerRound"}));
    run(&mut s, "occurrence.move", json!({"occurrence": owner["occurrence"], "translate": [100, 0, 0]}));
    let other = run(&mut s, "component.create", json!({"name": "Other", "parent": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": other["occurrence"], "translate": [200, 0, 0]}));
    let active = s.active_component;
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "RootBox", "command": "solid.box", "params": {"length": 4, "width": 4, "height": 4, "corner": [2, 0, 0]}}),
    );
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "OwnedBox", "command": "solid.box", "params": {"length": 4, "width": 4, "height": 4, "corner": [110, 0, 0]}}),
    );
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "OwnerRound", "command": "solid.fillet", "params": {"edges": [[112, 0, 4]], "radius": 0.75, "body": "OwnedBody"}}),
    );
    assert_eq!(s.active_component, active, "editing must not activate the owner in the real session");
    assert_eq!(s.doc.find_feature("OwnedBox").unwrap().component, owner["component"].as_u64().unwrap());
    let root = run(&mut s, "inspect.measure", json!({"bodies": ["RootBody"]}));
    let owned = run(&mut s, "inspect.measure", json!({"bodies": ["OwnedBody"]}));
    assert!((root["bodies"][0]["bbox"]["min"][0].as_f64().unwrap() - 2.0).abs() < 1e-8);
    assert!((owned["bodies"][0]["bbox"]["min"][0].as_f64().unwrap() - 110.0).abs() < 1e-8);
}

#[test]
fn redefining_fillet_style_keeps_primary_parameter_and_downstream_references() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 10, 30]], "radius": 2, "name": "Round"}));
    let parameter = s.doc.find_feature("Round").unwrap().param_names[0].clone();
    run(&mut s, "solid.box", json!({"length": parameter, "width": 2, "height": 2, "corner": [50, 0, 0], "name": "Dependent"}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Round", "command": "solid.fillet", "params": {"edges": [[10, 10, 30]], "radius": 3, "type": "chord"}}),
    );
    assert_eq!(s.doc.find_feature("Round").unwrap().param_names[0], parameter);
    let dependent = s.doc.find_feature("Dependent").unwrap().id;
    assert!(s.model.result(dependent).unwrap().error.is_none());
    let value = run(&mut s, "expr.evaluate", json!({"expression": parameter}));
    assert_eq!(value["value"], 3.0);
}

#[test]
fn inserting_variable_fillet_control_preserves_parameters_at_existing_positions() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30}));
    run(
        &mut s,
        "solid.fillet",
        json!({"edges": [[10, 10, 30]], "radius": 2, "radius2": 2, "type": "variable", "start": [10, 0, 30], "mid": [[0.25, 3], [0.75, 4]], "name": "Round"}),
    );
    let parameters = s.doc.find_feature("Round").unwrap().param_names.clone();
    run(&mut s, "solid.box", json!({"length": parameters[2], "width": parameters[3], "height": 2, "corner": [50, 0, 0], "name": "Dependent"}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let original = volume(&mut s);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Round", "command": "solid.fillet", "params": {"edges": [[10, 10, 30]], "radius": 2, "radius2": 2, "type": "variable", "start": [10, 0, 30], "mid": [[0.1, 2.5], [0.25, 3], [0.75, 4]]}}),
    );
    let edited = s.doc.find_feature("Round").unwrap();
    assert_eq!(edited.param_names[0..2], parameters[0..2]);
    assert_eq!(edited.param_names[3..5], parameters[2..4]);
    assert!(!parameters.contains(&edited.param_names[2]), "the inserted control needs a new dimension");
    let dependent = s.doc.find_feature("Dependent").unwrap().id;
    assert!(s.model.result(dependent).unwrap().error.is_none());
    let length = run(&mut s, "expr.evaluate", json!({"expression": parameters[2]}));
    let width = run(&mut s, "expr.evaluate", json!({"expression": parameters[3]}));
    assert_eq!(length["value"], 3.0);
    assert_eq!(width["value"], 4.0);
    let edited_names = s.doc.find_feature("Round").unwrap().param_names.clone();
    let edited_volume = volume(&mut s);
    assert!(edited_volume < original);
    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let mut reopened = Session::new(solidcraft_io::read_design(&bytes).unwrap());
    assert_eq!(reopened.doc.find_feature("Round").unwrap().param_names, edited_names);
    assert!(reopened.model.result(dependent).unwrap().error.is_none());
    assert!((volume(&mut reopened) - edited_volume).abs() < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.find_feature("Round").unwrap().param_names, parameters);
    assert!((volume(&mut s) - original).abs() < 1e-6);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.find_feature("Round").unwrap().param_names, edited_names);
    assert!((volume(&mut s) - edited_volume).abs() < 1e-6);
}

#[test]
fn timeline_folders_are_command_backed_saved_undoable_and_follow_feature_ids() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Base"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 5, 10]], "radius": 1, "name": "Round"}));
    let base = s.doc.find_feature("Base").unwrap().id;
    let round = s.doc.find_feature("Round").unwrap().id;

    let made = run(&mut s, "timeline.group", json!({"name": "Housing", "features": ["Base", round]}));
    let group = made["group"].as_u64().unwrap();
    assert_eq!(s.doc.timeline_groups[0].features, vec![base, round]);
    run(&mut s, "timeline.rename", json!({"feature": base, "name": "Foundation"}));
    assert_eq!(s.doc.timeline_groups[0].features, vec![base, round], "folders follow stable ids, not names");
    run(&mut s, "timeline.rename_group", json!({"group": group, "name": "Main housing"}));
    run(&mut s, "timeline.move_to_group", json!({"features": [round], "group": null}));
    assert_eq!(s.doc.timeline_groups[0].features, vec![base]);

    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.timeline_groups, s.doc.timeline_groups);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.timeline_groups[0].features, vec![base, round]);
    run(&mut s, "timeline.delete", json!({"features": [base]}));
    assert_eq!(s.doc.timeline_groups[0].features, vec![round], "deleted features leave folders cleanly");
    run(&mut s, "timeline.ungroup", json!({"group": group}));
    assert!(s.doc.timeline_groups.is_empty());
}

/// `timeline.delete` and `timeline.suppress` with the history rolled back name, in `failing`, the
/// features after the marker that they break, as `selection.delete` does (#3471). Before, only
/// the features before the marker were checked, so the reply said nothing broke and the error
/// marks turned up only once the history was rolled forward. With the marker before or after the
/// feature, the reply is the one the same change at the end of the history gives.
#[test]
fn deleting_or_suppressing_in_a_rolled_back_history_names_the_features_after_the_marker_it_breaks() {
    // A, B, C with the marker at `marker`: C cuts the plate A makes; B makes another body.
    let design = |marker: Option<usize>| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"name": "A", "body_name": "Plate", "length": 10, "width": 10, "height": 10}));
        run(&mut s, "solid.box", json!({"name": "B", "body_name": "Other", "corner": [30, 0, 0], "length": 10, "width": 10, "height": 10}));
        run(
            &mut s,
            "solid.box",
            json!({"name": "C", "corner": [2, 2, 2], "length": 3, "width": 3, "height": 3, "operation": "cut", "targets": "Plate"}),
        );
        if let Some(position) = marker {
            run(&mut s, "timeline.roll_to", json!({"position": position}));
        }
        s
    };
    for (cmd, params) in [("timeline.delete", json!({"feature": "A"})), ("timeline.suppress", json!({"feature": "A", "suppressed": true}))] {
        for marker in [None, Some(0), Some(1), Some(2)] {
            let mut s = design(marker);
            let reply = run(&mut s, cmd, params.clone());
            run(&mut s, "timeline.roll_to", json!({"position": "end"}));
            let cut = s.doc.find_feature("C").map(|f| f.id).unwrap();
            let error = s.model.result(cut).and_then(|r| r.error.clone()).expect("C fails without the plate it cuts");
            assert_eq!(reply["failing"], json!([{"feature": "C", "error": error}]), "{cmd}, marker {marker:?}: {reply}");
            // What breaks nothing says nothing, rolled back too.
            let mut other = params.clone();
            other["feature"] = json!("B");
            let reply = run(&mut design(marker), cmd, other);
            assert!(reply.get("failing").is_none(), "{cmd}, marker {marker:?}: {reply}");
        }
    }
}

/// #14884: deleting the last feature behind the rollback marker leaves the marker at the end of
/// the history. Nothing is rolled back then, but the commands that move bodies, features and
/// placements into a component still refused as if it were. While a feature is still behind the
/// marker, they keep refusing.
#[test]
fn deleting_the_last_feature_behind_the_marker_lets_things_move_into_a_component() {
    for command in ["component.from_bodies", "component.move_bodies", "component.move_features", "browser.reparent", "occurrence.reparent"] {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Part"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let other = run(&mut s, "component.create", json!({"name": "Other"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "name": "BoxA"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new_body", "name": "BoxB"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 50, 0], "operation": "new_body", "name": "BoxC"}));
        run(&mut s, "timeline.rollback", json!({"position": 1}));
        run(&mut s, "timeline.delete", json!({"feature": "BoxB"}));
        assert_eq!(s.doc.marker, Some(s.doc.features.len() - 1), "{command}: BoxC is behind the marker");
        let body = s.model.state().bodies.first().map(|b| b.name.clone()).expect("BoxA's body");
        let params = match command {
            "component.from_bodies" => json!({"bodies": [body]}),
            "component.move_bodies" | "browser.reparent" => json!({"bodies": [body], "component": part["component"]}),
            "component.move_features" => json!({"features": ["BoxA"], "component": part["component"]}),
            _ => json!({"occurrence": part["occurrence"], "parent": other["component"]}),
        };
        let refused = s.execute(command, &params).unwrap_err().to_string();
        assert!(
            refused.contains("finish timeline rollback") && refused.contains("timeline.roll_to_end"),
            "{command}: BoxC is still behind the marker: {refused}"
        );
        run(&mut s, "timeline.delete", json!({"feature": "BoxC"}));
        assert_eq!(s.doc.marker, Some(s.doc.features.len()), "{command}: the marker stays at the end of the history");
        let reply = run(&mut s, command, params);
        assert!(!s.doc.marker.is_some_and(|m| m < s.doc.features.len()), "{command}: nothing is behind the marker afterwards");
        let target = part["component"].as_u64();
        match command {
            "occurrence.reparent" => {
                let moved = s.doc.occurrences.iter().find(|o| Some(o.id) == part["occurrence"].as_u64()).expect("Part's placement");
                assert_eq!(Some(moved.parent), other["component"].as_u64(), "{command}: Part sits in Other now");
            }
            "component.move_features" => {
                assert_eq!(s.doc.find_feature("BoxA").map(|f| f.component), target, "{command}: BoxA is in Part now");
            }
            _ => {
                let expected = if command == "component.from_bodies" { reply["components"][0]["component"].as_u64() } else { target };
                let moved = s.model.state().bodies.iter().find(|b| b.name == body).map(|b| s.doc.model_body_component(b));
                assert_eq!(moved, expected, "{command}: the body is in the target component now");
                assert_ne!(moved, Some(0), "{command}: the body left the root component");
            }
        }
    }
}

/// #9373: editing a feature inside a timeline folder left the id of the edit's trial feature in
/// the folder and gave that id out again, so every edit there added it once more, and a feature
/// made later took it and was listed twice: the saved design then would not open. Edited, the
/// folder keeps its own features, once each, and the design opens again.
#[test]
fn editing_a_feature_inside_a_folder_leaves_the_folder_as_it_was() {
    let mut s = Session::default();
    for (name, height) in [("Base", 10), ("Post", 20), ("Pin", 30)] {
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": height, "operation": "new", "name": name}));
    }
    let ids: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    run(&mut s, "timeline.group", json!({"name": "Parts", "features": ids}));
    for width in [5, 6, 7] {
        run(&mut s, "timeline.redefine", json!({"feature": "Post", "command": "solid.box", "params": {"length": 4, "width": width, "height": 20}}));
    }
    assert_eq!(s.doc.timeline_groups[0].features, ids, "no trial feature is left in the folder");
    let made =
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "operation": "new", "name": "Later"}))["feature"].as_u64().unwrap();
    assert!(!s.doc.timeline_groups[0].features.contains(&made), "a feature made after the folder is not in it");
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.timeline_groups, s.doc.timeline_groups);
}

#[test]
fn timeline_reorders_selected_features_as_one_block_and_removes_folders_in_one_step() {
    let mut s = Session::default();
    for (name, body, x) in [("First", "FirstBody", 0), ("Second", "SecondBody", 20), ("Third", "ThirdBody", 40)] {
        run(
            &mut s,
            "solid.box",
            json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new_body", "name": name, "body_name": body}),
        );
    }
    let names = |session: &Session| session.doc.features.iter().map(|feature| feature.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&s), vec!["First", "Second", "Third"]);

    run(&mut s, "timeline.reorder_many", json!({"features": ["First", "Third"], "position": 3}));
    assert_eq!(names(&s), vec!["Second", "First", "Third"], "selected features keep their relative order");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(names(&s), vec!["First", "Second", "Third"]);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(names(&s), vec!["Second", "First", "Third"]);
    run(&mut s, "edit.undo", json!({}));

    let first = new_folder(&mut s, json!({"name": "One", "features": ["First"]}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.timeline_groups.is_empty(), "creating a folder is undoable");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.timeline_groups.first().map(|group| group.id), Some(first));
    let second = run(&mut s, "timeline.group", json!({"name": "Two", "features": ["Second"]}))["group"].as_u64().unwrap();
    run(&mut s, "timeline.ungroup", json!({"groups": [first, second]}));
    assert!(s.doc.timeline_groups.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.timeline_groups.len(), 2, "removing several folders is one undoable command");
    run(&mut s, "edit.redo", json!({}));
    assert!(s.doc.timeline_groups.is_empty(), "removing folders is redoable");
}

#[test]
fn timeline_folders_refuse_unknown_non_contiguous_and_split_contents() {
    let mut s = Session::default();
    for (name, body, x) in [("First", "FirstBody", 0), ("Second", "SecondBody", 20), ("Third", "ThirdBody", 40)] {
        run(
            &mut s,
            "solid.box",
            json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new_body", "name": name, "body_name": body}),
        );
    }
    let before = s.doc.clone();
    let error = s.execute("timeline.group", &json!({"features": ["First", "Third"]})).unwrap_err().to_string();
    assert!(error.contains("contiguous"), "{error}");
    assert_eq!(s.doc, before);

    let group = run(&mut s, "timeline.group", json!({"name": "Pair", "features": ["First", "Second"]}))["group"].as_u64().unwrap();
    let before = s.doc.clone();
    let error = s.execute("timeline.reorder_many", &json!({"features": ["First"], "position": 3})).unwrap_err().to_string();
    assert!(error.contains("contiguous"), "{error}");
    assert_eq!(s.doc, before, "a refused reorder must not split the folder");

    for params in [json!({"features": [999_u64], "group": group}), json!({"groups": [999_u64], "group": group})] {
        let error = s.execute("timeline.move_to_group", &params).unwrap_err().to_string();
        assert!(error.contains("no feature") || error.contains("no timeline folder"), "{error}");
    }

    let mut damaged: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let first = s.doc.find_feature("First").unwrap().id;
    let third = s.doc.find_feature("Third").unwrap().id;
    damaged["timeline_groups"] = json!([{"id": 1, "name": "Broken", "features": [first, third]}]);
    let error = solidcraft_doc::Document::from_json(&damaged.to_string()).unwrap_err().to_string();
    assert!(error.contains("not contiguous"), "{error}");
}

#[test]
fn deleted_timeline_group_ids_are_not_reused_after_reopening() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Block"}));
    let params = json!({"features": ["Block"]});
    let first = run(&mut s, "timeline.group", params.clone())["group"].as_u64().unwrap();
    run(&mut s, "timeline.ungroup", json!({"group": first}));
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    *s.doc_mut() = doc;
    let second = run(&mut s, "timeline.group", params)["group"].as_u64().unwrap();
    assert!(second > first, "deleted folder {first} was reused as {second}");
    assert!(s.execute("timeline.rename_group", &json!({"group": first, "name": "Stale reference"})).is_err());
}

/// A new folder's automatic name skips the names folders have: once the first of two folders went,
/// the next new folder was a second `Folder2`.
#[test]
fn automatic_folder_names_skip_names_in_use() {
    let mut s = Session::default();
    let first = run(&mut s, "timeline.group", json!({}))["group"].as_u64().unwrap();
    run(&mut s, "timeline.group", json!({}));
    run(&mut s, "timeline.ungroup", json!({"group": first}));
    assert_eq!(run(&mut s, "timeline.group", json!({}))["name"], "Folder3");
    let made = super::new_folder(&mut s, "", Vec::new(), Vec::new(), None, "timeline.group").unwrap();
    let name = s.doc.timeline_groups.iter().find(|folder| folder.id == made).map(|folder| folder.name.clone());
    assert_eq!(name.as_deref(), Some("Folder4"));
}

/// #33072. The window can evaluate a timeline move on a copy before running it
/// on the session. A large history can evict the rebuilt states between runs.
#[test]
fn timeline_moves_reuse_the_results_evaluated_ahead() {
    for cmd in ["timeline.move_many", "timeline.reorder_many", "timeline.reorder"] {
        let mut s = Session::default();
        for (i, name) in ["First", "Second", "Third", "Fourth"].into_iter().enumerate() {
            run(
                &mut s,
                "solid.box",
                json!({"length":10,"width":10,"height":10,"corner":[i * 20,0,0],"operation":"new_body","name":name,"body_name":format!("{name}Body")}),
            );
        }
        let args = match cmd {
            "timeline.move_many" => {
                let folder = run(&mut s, "timeline.group", json!({"name":"Parts","features":["First","Second","Third","Fourth"]}));
                json!({"features":["First","Second"],"group":folder["group"],"position":4,"active":true})
            }
            "timeline.reorder_many" => json!({"features":["First","Second"],"position":4}),
            _ => json!({"feature":"Third","position":0}),
        };
        let before = (*s.doc).clone();
        *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
        let ahead = s.ahead();
        let kept = ahead.kept();
        let predicted = ahead.replies(&[(cmd.to_string(), args.clone())]);
        assert!(predicted.iter().all(Result::is_ok), "{cmd}: {predicted:?}");
        assert!(!kept.is_empty(), "{cmd} kept nothing from the move");
        // Evict the shared cache so this replay can only use the retained results.
        *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
        let builds = s.model.recomputed;
        s.model.keep(Some(kept.clone()));
        let actual = run(&mut s, cmd, args);
        assert_eq!(&actual, predicted[0].as_ref().unwrap(), "{cmd}");
        assert_eq!(s.model.recomputed, builds, "{cmd} built the move again");
        assert!(s.model.kept().is_some_and(|k| std::sync::Arc::ptr_eq(&k, &kept)), "{cmd} lost the remaining batch's results");
        s.model.keep(None);
        assert_eq!(s.doc.features[0].name, "Third", "{cmd}");
        assert_eq!(s.model.state().bodies.len(), 4);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(*s.doc, before, "{cmd}");
    }
}

#[test]
fn timeline_move_many_is_atomic_and_one_undo_step() {
    let mut s = Session::default();
    for (name, body, x) in [("First", "FirstBody", 0), ("Second", "SecondBody", 20), ("Third", "ThirdBody", 40)] {
        run(
            &mut s,
            "solid.box",
            json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new_body", "name": name, "body_name": body}),
        );
    }
    let group = run(&mut s, "timeline.group", json!({"name": "Pair", "features": ["First"]}))["group"].as_u64().unwrap();
    let before = (*s.doc).clone();
    run(&mut s, "timeline.move_many", json!({"features": ["Third"], "group": group, "position": 1}));
    assert_eq!(s.doc.features.iter().map(|feature| feature.name.as_str()).collect::<Vec<_>>(), vec!["First", "Third", "Second"]);
    assert_eq!(s.doc.timeline_groups[0].features.len(), 2);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(*s.doc, before, "one undo restores both order and folder membership");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.timeline_groups[0].features.len(), 2);

    let child = run(&mut s, "timeline.group", json!({"name": "Child", "features": ["Second"]}))["group"].as_u64().unwrap();
    let before_parent = (*s.doc).clone();
    let parent = new_folder(&mut s, json!({"name": "Parent", "groups": [group, child]}));
    assert!(s.doc.timeline_groups.iter().filter(|folder| folder.parent == Some(parent)).count() == 2);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(*s.doc, before_parent, "creating a parent for selected folders is one undo step");
}

/// `active` moves features across the history marker together with the reorder: one undo step
/// restores both the order and the marker. Before, moving a feature more than one step behind the
//  history marker would need two undo steps: one to retore the order and one to move the marker
#[test]
fn timeline_moves_across_the_marker_are_one_undo_step() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20), ("C", 40), ("D", 60)] {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new_body", "name": name}));
    }
    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    let names = |s: &Session| s.doc.features.iter().map(|feature| feature.name.clone()).collect::<Vec<_>>();
    let before = (*s.doc).clone();

    // A B | C D: B moves between C and D, rolled back; C stays rolled back.
    run(&mut s, "timeline.move_many", json!({"features": ["B"], "position": 3, "active": false}));
    assert_eq!((names(&s), s.doc.marker), (vec!["A".into(), "C".into(), "B".into(), "D".into()], Some(1)));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(*s.doc, before, "one undo restores both order and marker");

    // B stays in place and only crosses the marker; and back again with `timeline.reorder`.
    run(&mut s, "timeline.move_many", json!({"features": ["B"], "position": 2, "active": false}));
    assert_eq!((names(&s), s.doc.marker), (vec!["A".into(), "B".into(), "C".into(), "D".into()], Some(1)));
    run(&mut s, "timeline.reorder", json!({"feature": "B", "position": 1, "active": true}));
    assert_eq!(s.doc.marker, Some(2));
    run(&mut s, "timeline.reorder", json!({"feature": "C", "position": 2, "active": true}));
    run(&mut s, "timeline.reorder", json!({"feature": "D", "position": 3, "active": true}));
    assert_eq!(s.doc.marker, None, "every feature active again");

    let undo = s.undo.len();
    let error = s.execute("timeline.reorder", &json!({"feature": "A", "position": 0, "active": false})).unwrap_err().to_string();
    assert!(error.contains("behind the history marker"), "{error}");
    assert_eq!(s.undo.len(), undo, "a refused move adds no undo step");
}

/// #5962: a reorder that breaks a feature is refused unless `allow_errors`; with it the move is
/// made, the reply lists what broke, and one undo puts the order back. For both reorder commands.
#[test]
fn reorder_with_allow_errors_is_made_and_lists_what_broke() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Base"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 5, 10]], "radius": 1, "name": "Round"}));
    let order = |s: &Session| s.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
    let before = s.doc.clone();
    for (cmd, params) in
        [("timeline.reorder", json!({"feature": "Round", "position": 0})), ("timeline.reorder_many", json!({"features": ["Round"], "position": 0}))]
    {
        let error = s.execute(cmd, &params).unwrap_err().to_string();
        assert!(error.contains("breaks Round"), "{cmd}: {error}");
        assert_eq!(s.doc, before, "{cmd}: refused, nothing moved");
        let mut anyway = params.clone();
        anyway["allow_errors"] = json!(true);
        let r = run(&mut s, cmd, anyway);
        assert_eq!(order(&s), ["Round", "Base"], "{cmd}");
        let broken = r["broken"].as_array().unwrap();
        assert_eq!(broken.len(), 1, "{cmd}: {r}");
        assert_eq!(broken[0]["feature"], "Round", "{cmd}: {r}");
        assert!(broken[0]["error"].as_str().is_some_and(|e| !e.is_empty()), "{cmd}: {r}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc, before, "{cmd}: one undo puts the order back");
    }
    // A move that breaks nothing says so, and refuses anything but a boolean.
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "operation": "new", "name": "Other"}));
    let r = run(&mut s, "timeline.reorder_many", json!({"features": ["Other"], "position": 0, "allow_errors": true}));
    assert_eq!(r["broken"], json!([]));
    assert!(s.execute("timeline.reorder", &json!({"feature": "Other", "position": 2, "allow_errors": "yes"})).is_err());
    // `reorder_many` takes `active` too: the moved feature ends up behind the history marker.
    run(&mut s, "timeline.reorder_many", json!({"features": ["Other"], "position": 3, "active": false}));
    assert_eq!(order(&s).last().map(String::as_str), Some("Other"));
    assert_eq!(s.doc.marker, Some(2));
}

#[test]
fn failed_timeline_move_many_keeps_folder_membership_and_order() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Base"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 5, 10]], "radius": 1, "name": "Round"}));
    let group = run(&mut s, "timeline.group", json!({"name": "Destination"}))["group"].as_u64().unwrap();
    let before = s.doc.clone();
    let undo = s.undo.len();
    let error = s.execute("timeline.move_many", &json!({"features": ["Base"], "group": group, "position": 2})).unwrap_err().to_string();
    assert!(error.contains("breaks"), "{error}");
    assert_eq!(s.doc, before);
    assert_eq!(s.undo.len(), undo, "a refused atomic move adds no undo step");
}

#[test]
fn timeline_move_many_with_allow_errors_moves_block_into_folder_and_lists_broken() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Base"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[10, 5, 10]], "distance": 1, "name": "Bevel"}));
    let group = new_folder(&mut s, json!({"name": "Body", "features": ["Base", "Bevel"]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 2, "name": "Extension"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, -5], "p1": [15, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Extension", "distance": 12, "operation": "join", "name": "Extend"}));

    let before = s.doc.clone();
    let undo = s.undo.len();
    let error =
        s.execute("timeline.move_many", &json!({"features": ["Extension", "Extend"], "group": group, "position": 1})).unwrap_err().to_string();
    assert!(error.contains("breaks Bevel"), "{error}");
    assert_eq!(s.doc, before);
    assert_eq!(s.undo.len(), undo, "a refused move adds no undo step");

    let error = s
        .execute("timeline.move_many", &json!({"features": ["Extension", "Extend"], "group": group, "position": 1, "allow_errors": "yes"}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("`allow_errors` must be true or false"), "{error}");
    assert_eq!(s.doc, before);

    let r = run(&mut s, "timeline.move_many", json!({"features": ["Extension", "Extend"], "group": group, "position": 1, "allow_errors": true}));
    assert_eq!(feature_names(&s), ["Base", "Extension", "Extend", "Bevel"]);
    let folder = s.doc.timeline_groups.iter().find(|f| f.id == group).unwrap();
    let expected_ids: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    assert_eq!(folder.features, expected_ids, "both moved features join the folder with the box and chamfer");
    let broken = r["broken"].as_array().unwrap();
    assert_eq!(broken.len(), 1, "{r}");
    assert_eq!(broken[0]["feature"], "Bevel", "{r}");
    assert!(broken[0]["error"].as_str().is_some_and(|e| !e.is_empty()), "{r}");

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, before, "one undo restores both order and folder membership");
}

#[test]
fn timeline_move_many_with_active_true_reports_features_broken_after_marker_advances() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Base"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[10, 5, 10]], "distance": 1, "name": "Bevel"}));
    let group = run(&mut s, "timeline.group", json!({"name": "Body", "features": ["Base", "Bevel"]}))["group"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 2, "name": "Extension"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, -5], "p1": [15, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Extension", "distance": 12, "operation": "join", "name": "Extend"}));

    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    assert_eq!(s.doc.marker, Some(2));
    let before = s.doc.clone();
    let undo = s.undo.len();

    let error = s
        .execute("timeline.move_many", &json!({"features": ["Extension", "Extend"], "group": group, "position": 1, "active": true}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("breaks Bevel"), "{error}");
    assert_eq!(s.doc, before);
    assert_eq!(s.undo.len(), undo, "a refused move adds no undo step");

    let r = run(
        &mut s,
        "timeline.move_many",
        json!({"features": ["Extension", "Extend"], "group": group, "position": 1, "active": true, "allow_errors": true}),
    );
    assert_eq!(feature_names(&s), ["Base", "Extension", "Extend", "Bevel"]);
    assert_eq!(s.doc.marker, None, "active: true brings all features before the marker");
    let broken = r["broken"].as_array().unwrap();
    assert_eq!(broken.len(), 1, "{r}");
    assert_eq!(broken[0]["feature"], "Bevel", "{r}");
    assert!(broken[0]["error"].as_str().is_some_and(|e| !e.is_empty()), "{r}");

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, before, "one undo restores order, folder membership and marker");
}

#[test]
fn timeline_folders_can_nest_and_reject_cycles() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Base"}));
    let root = new_folder(&mut s, json!({"name": "Root"}));
    let child = new_folder(&mut s, json!({"name": "Child", "parent": root}));
    assert_eq!(s.doc.timeline_groups.iter().find(|group| group.id == child).unwrap().parent, Some(root));
    run(&mut s, "timeline.move_to_group", json!({"groups": [child], "group": null}));
    assert_eq!(s.doc.timeline_groups.iter().find(|group| group.id == child).unwrap().parent, None);
    run(&mut s, "timeline.move_to_group", json!({"groups": [child], "group": root}));
    let error = s.execute("timeline.move_to_group", &json!({"groups": [root], "group": child})).unwrap_err().to_string();
    assert!(error.contains("itself") || error.contains("descendant"), "{error}");
    let before = s.doc.clone();
    let error = s.execute("timeline.move_many", &json!({"groups": [root], "group": child, "position": 0})).unwrap_err().to_string();
    assert!(error.contains("itself") || error.contains("descendant"), "{error}");
    assert_eq!(s.doc, before);
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.timeline_groups, s.doc.timeline_groups);
    run(&mut s, "timeline.ungroup", json!({"group": root}));
    assert_eq!(s.doc.timeline_groups.iter().find(|group| group.id == child).unwrap().parent, None, "deleting a folder promotes its children");
}

/// Boxes named `names` along x, each apart from the others.
fn boxes(names: &[&str]) -> Session {
    let mut s = Session::default();
    for (i, name) in names.iter().enumerate() {
        let corner = [20 * i, 0, 0];
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner, "operation": "new_body", "name": name}));
    }
    s
}

/// The names of the features the folder `id` itself holds.
fn folder_names(s: &Session, id: ObjectId) -> Vec<String> {
    let folder = s.doc.timeline_groups.iter().find(|folder| folder.id == id).unwrap();
    folder.features.iter().map(|feature| s.doc.feature(*feature).unwrap().name.clone()).collect()
}

/// #33865: features moved into a folder they are not next to go to its end, or to its start when
/// they stand before it, in one undo step; a folder moves with what it holds. Where the end would
/// break a feature they go to the start, and where both would, the command refuses.
#[test]
fn features_moved_into_a_folder_go_next_to_what_it_holds() {
    let mut s = boxes(&["A", "B", "C", "D", "E"]);
    let folder = new_folder(&mut s, json!({"name": "Mid", "features": ["B", "C"]}));
    let before = s.doc.clone();
    run(&mut s, "timeline.move_to_group", json!({"features": ["E"], "group": folder}));
    assert_eq!(feature_names(&s), ["A", "B", "C", "E", "D"]);
    assert_eq!(folder_names(&s, folder), ["B", "C", "E"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, before, "one undo step");

    let mut s = boxes(&["A", "B", "C", "D"]);
    let folder = new_folder(&mut s, json!({"name": "Last", "features": ["C", "D"]}));
    run(&mut s, "timeline.move_to_group", json!({"features": ["A"], "group": folder}));
    assert_eq!(feature_names(&s), ["B", "A", "C", "D"], "from before the folder: to its start");
    assert_eq!(folder_names(&s, folder), ["A", "C", "D"]);

    // An empty folder: the features go next to each other. A folder goes with what it holds.
    let mut s = boxes(&["A", "B", "C", "D"]);
    let empty = new_folder(&mut s, json!({"name": "Empty"}));
    run(&mut s, "timeline.move_to_group", json!({"features": ["A", "C"], "group": empty}));
    assert_eq!(feature_names(&s), ["B", "A", "C", "D"]);
    let first = new_folder(&mut s, json!({"name": "First", "features": ["B"]}));
    let last = new_folder(&mut s, json!({"name": "End", "features": ["D"]}));
    run(&mut s, "timeline.move_to_group", json!({"groups": [last], "group": first}));
    assert_eq!(feature_names(&s), ["B", "D", "A", "C"]);
    assert_eq!(s.doc.timeline_groups.iter().find(|group| group.id == last).unwrap().parent, Some(first));

    // Behind the history marker, a feature that joins an active folder becomes active with it.
    let mut s = boxes(&["A", "B", "C", "D"]);
    let folder = new_folder(&mut s, json!({"name": "Front", "features": ["A"]}));
    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    run(&mut s, "timeline.move_to_group", json!({"features": ["D"], "group": folder}));
    assert_eq!(feature_names(&s), ["A", "D", "B", "C"]);
    assert_eq!(s.doc.marker, Some(3), "B stays active and C stays rolled back");
}

/// #33865: a fillet can't join a folder that stands before its box, and nothing changes.
#[test]
fn a_feature_moved_into_a_folder_before_what_it_needs_is_refused() {
    let mut s = boxes(&["A", "B", "C"]);
    let folder = new_folder(&mut s, json!({"name": "Front", "features": ["A"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[50, 5, 10]], "radius": 1, "name": "Round"}));
    let before = s.doc.clone();
    let error = s.execute("timeline.move_to_group", &json!({"features": ["Round"], "group": folder})).unwrap_err().to_string();
    assert!(error.contains("Round"), "{error}");
    assert_eq!(s.doc, before);
}

/// #36205: features taken out of the middle of a folder go right after it, as `timeline.move_many`
/// with `after` puts them, instead of being refused because the folder would be in two pieces.
#[test]
fn features_moved_out_of_the_middle_of_a_folder_go_right_after_it() {
    let mut s = boxes(&["A", "B", "C", "D", "E", "F", "G", "H", "I", "Outside"]);
    run(&mut s, "timeline.suppress", json!({"feature": "I", "suppressed": true}));
    let folder = new_folder(&mut s, json!({"name": "X", "features": ["A", "B", "C", "D", "E", "F", "G", "H", "I"]}));
    let before = s.doc.clone();
    let undo = s.undo.len();
    for (block, order, kept) in [
        (vec!["D", "E", "F", "G", "H"], "A B C I D E F G H Outside", "A B C I"),
        (vec!["D"], "A B C E F G H I D Outside", "A B C E F G H I"),
        (vec!["H"], "A B C D E F G I H Outside", "A B C D E F G I"),
        // B is in the way and I is not; both keep their order after the folder.
        (vec!["I", "B"], "A C D E F G H B I Outside", "A C D E F G H"),
        // A already stands ahead of what the folder keeps, so it stays there.
        (vec!["A", "D"], "A B C E F G H I D Outside", "B C E F G H I"),
    ] {
        let reply = run(&mut s, "timeline.move_to_group", json!({"features": block, "group": null}));
        assert_eq!(reply["features"].as_array().map(Vec::len), Some(block.len()), "{reply}");
        assert_eq!(feature_names(&s).join(" "), order, "{block:?}");
        assert_eq!(folder_names(&s, folder).join(" "), kept, "{block:?}");
        assert!(s.doc.find_feature("I").unwrap().suppressed, "{block:?}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{block:?}");
        assert_eq!(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().timeline_groups, s.doc.timeline_groups);
        let moved = s.doc.clone();
        assert_eq!(s.undo.len(), undo + 1, "{block:?}: one undo step");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc, before, "{block:?}: one undo restores order and folder");
        if !block.contains(&"I") && !block.contains(&"A") {
            run(&mut s, "timeline.move_many", json!({"features": block, "group": null, "after": "I"}));
            assert_eq!(s.doc, moved, "{block:?}: the same design as timeline.move_many");
            run(&mut s, "edit.undo", json!({}));
        }
    }
}

/// #36205: the move is refused, naming the feature in the way, when one the folder keeps needs a
/// feature that would now come after it. The design and the undo steps stay as they were.
#[test]
fn features_a_later_folder_feature_needs_do_not_move_out_of_the_folder() {
    let mut s = boxes(&["Plate"]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Outline"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [8, 8]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 5, "operation": "join", "name": "Boss"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 5]], "radius": 1, "name": "Round"}));
    let folder = new_folder(&mut s, json!({"name": "X", "features": ["Plate", "Outline", "Boss", "Round"]}));
    new_folder(&mut s, json!({"name": "Around", "groups": [folder]}));
    // At the end, and with everything after Plate rolled back.
    for marker in [json!("end"), json!(1)] {
        run(&mut s, "timeline.roll_to", json!({"position": marker}));
        let before = s.doc.clone();
        let undo = s.undo.len();
        let error = s.execute("timeline.move_to_group", &json!({"features": ["Outline"], "group": null})).unwrap_err().to_string();
        assert!(error.contains("after timeline folder `Around`") && error.contains("Boss"), "marker {marker}: {error}");
        assert_eq!((&s.doc, s.undo.len()), (&before, undo), "marker {marker}: a refused move changes nothing");
    }
}

/// #36205: out of a nested folder, features go after the outermost one; a nested folder taken out
/// of the middle goes there whole. Joints leave a folder only when the call names them.
#[test]
fn moving_out_of_the_middle_of_nested_folders_keeps_every_folder_and_joint() {
    let mut s = boxes(&["A", "B", "C", "D", "E", "F", "G", "H"]);
    run(&mut s, "component.create", json!({"name": "Part"}));
    let joint = run(&mut s, "joint.as_built", json!({"type": "revolute", "a": 0, "b": "Part", "name": "Hinge"}))["joint"].as_u64().unwrap();
    let inner = new_folder(&mut s, json!({"name": "Inner", "features": ["B", "C", "D"], "joints": [joint]}));
    let outer = new_folder(&mut s, json!({"name": "Outer", "features": ["A", "E"], "groups": [inner]}));
    let other = new_folder(&mut s, json!({"name": "Other", "features": ["F", "G", "H"]}));
    let before = s.doc.clone();
    let undo = s.undo.len();
    for (params, order, inside, parent, joints) in [
        (json!({"features": ["C"]}), "A B D E C F G H", "B D", Some(outer), vec![joint]),
        (json!({"features": ["C"], "joints": [joint]}), "A B D E C F G H", "B D", Some(outer), vec![]),
        (json!({"groups": [inner]}), "A E B C D F G H", "B C D", None, vec![joint]),
        (json!({"groups": [inner], "features": ["C"]}), "A E B D C F G H", "B D", None, vec![joint]),
        // Out of two folders at once: each feature goes after its own.
        (json!({"features": ["C", "G"]}), "A B D E C F H G", "B D", Some(outer), vec![joint]),
    ] {
        run(&mut s, "timeline.move_to_group", params.clone());
        assert_eq!(feature_names(&s).join(" "), order, "{params}");
        assert_eq!(folder_names(&s, inner).join(" "), inside, "{params}");
        assert_eq!(folder_names(&s, outer).join(" "), "A E", "{params}");
        assert!(folder_names(&s, other).join(" ").starts_with("F"), "{params}");
        let folder = s.doc.timeline_groups.iter().find(|folder| folder.id == inner).unwrap();
        assert_eq!((folder.parent, &folder.joints), (parent, &joints), "{params}");
        assert!(solidcraft_doc::Document::from_json(&s.doc.to_json()).is_ok(), "{params}");
        assert_eq!(s.undo.len(), undo + 1, "{params}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc, before, "{params}");
    }
}

/// #36205: a move out of the middle of a folder never switches a feature on or off. When the
/// history marker is where an active feature would end up behind it, the move is refused, saying
/// what to do, and changes nothing.
#[test]
fn moving_out_of_the_middle_of_a_folder_never_moves_a_feature_across_the_history_marker() {
    let active = |s: &Session| {
        let mut names = feature_names(s);
        names.truncate(s.doc.marker.unwrap_or(names.len()));
        names.sort();
        names
    };
    for (marker, refused) in [
        (0, None),
        (1, None),
        (2, Some("moving `B` out of timeline folder `X` would put it after the history marker, which rolls it back")),
        (3, Some("moving `B` and `C` out of timeline folder `X` would put them after the history marker, which rolls them back")),
        (4, Some("moving `B` and `C` out of timeline folder `X` would put them after the history marker, which rolls them back")),
        (5, None),
        (6, None),
    ] {
        let mut s = boxes(&["A", "B", "C", "D", "E", "Outside"]);
        new_folder(&mut s, json!({"name": "X", "features": ["A", "B", "C", "D", "E"]}));
        run(&mut s, "timeline.roll_to", json!({"position": marker}));
        let (before, was_active, undo) = (s.doc.clone(), active(&s), s.undo.len());
        let result = s.execute("timeline.move_to_group", &json!({"features": ["B", "C"], "group": null}));
        if let Some(why) = refused {
            let error = result.unwrap_err().to_string();
            assert!(error.contains(why) && error.contains("move the history marker past the folder first"), "marker {marker}: {error}");
            assert_eq!((&s.doc, s.undo.len()), (&before, undo), "marker {marker}: a refused move changes nothing");
            continue;
        }
        assert!(result.is_ok(), "marker {marker}: {result:?}");
        assert_eq!(feature_names(&s).join(" "), "A D E B C Outside", "marker {marker}");
        assert_eq!(active(&s), was_active, "marker {marker}: every feature stays on or off");
        assert_eq!(s.model.state().bodies.len(), was_active.len(), "marker {marker}: the active boxes are built");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc, before, "marker {marker}: one undo restores the order");
    }
}

/// Four separate boxes, `First`…`Fourth`, for the timeline folder tests.
fn four_boxes() -> Session {
    let mut s = Session::default();
    for (i, name) in ["First", "Second", "Third", "Fourth"].into_iter().enumerate() {
        let corner = [20 * i, 0, 0];
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner, "operation": "new_body", "name": name}));
    }
    s
}

fn feature_names(s: &Session) -> Vec<String> {
    s.doc.features.iter().map(|feature| feature.name.clone()).collect()
}

/// `four_boxes`, after which a box `X` is made and moved to the top: what a caller that read
/// First…Fourth finds when the timeline changed before its move (#34381).
fn four_boxes_and_x_on_top() -> Session {
    let mut s = four_boxes();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "operation": "new_body", "name": "X"}));
    run(&mut s, "timeline.reorder", json!({"feature": "X", "position": 0}));
    assert_eq!(feature_names(&s), ["X", "First", "Second", "Third", "Fourth"]);
    s
}

/// #34381: `after` and `before` name the place by a feature, found in the timeline as it is when
/// the command runs, so a move lands next to that feature after the timeline changed. Slot 1,
/// right after First when the caller read the timeline, is now before First.
#[test]
fn the_move_commands_land_next_to_the_feature_after_or_before_names() {
    let mut s = four_boxes_and_x_on_top();
    let r = run(&mut s, "timeline.reorder", json!({"feature": "Fourth", "after": "First"}));
    assert_eq!(feature_names(&s), ["X", "First", "Fourth", "Second", "Third"]);
    assert_eq!((r["position"].as_u64(), r["from"].as_u64(), r["moved"].as_bool()), (Some(2), Some(4), Some(true)), "{r}");
    // A feature ahead of its anchor: the slot is counted with the feature still in place.
    let fourth = s.doc.find_feature("Fourth").unwrap().id;
    run(&mut s, "timeline.reorder", json!({"feature": "First", "before": "Third"}));
    assert_eq!(feature_names(&s), ["X", "Fourth", "Second", "First", "Third"]);
    run(&mut s, "timeline.reorder", json!({"feature": "First", "after": fourth}));
    assert_eq!(feature_names(&s), ["X", "Fourth", "First", "Second", "Third"]);
    let r = run(&mut s, "timeline.reorder", json!({"feature": "First", "after": "Fourth"}));
    assert_eq!(r["moved"], false, "already right after Fourth: {r}");

    let mut s = four_boxes_and_x_on_top();
    let r = run(&mut s, "timeline.reorder_many", json!({"features": ["Third", "Fourth"], "after": "First"}));
    assert_eq!(feature_names(&s), ["X", "First", "Third", "Fourth", "Second"]);
    assert_eq!(r["position"], 2, "the reply gives the slot the anchor named: {r}");
    run(&mut s, "timeline.reorder_many", json!({"features": ["X", "First"], "before": "Second"}));
    assert_eq!(feature_names(&s), ["Third", "Fourth", "X", "First", "Second"]);

    let mut s = four_boxes_and_x_on_top();
    let r = run(&mut s, "timeline.move_many", json!({"features": ["Third", "Fourth"], "after": "First"}));
    assert_eq!(feature_names(&s), ["X", "First", "Third", "Fourth", "Second"]);
    assert_eq!(r["position"], 2, "{r}");
    run(&mut s, "timeline.move_many", json!({"features": ["Second"], "before": "X"}));
    assert_eq!(feature_names(&s), ["Second", "X", "First", "Third", "Fourth"]);
}

/// #34381: a call gives exactly one of `position`, `after` and `before`; an anchor the call moves,
/// or one not found, is refused, and the timeline stays as it was.
#[test]
fn the_move_commands_refuse_a_place_that_is_missing_doubled_moved_or_unknown() {
    let mut s = four_boxes_and_x_on_top();
    let folder = new_folder(&mut s, json!({"name": "Pair", "features": ["Second", "Third"]}));
    let before = s.doc.clone();
    for (id, params, message) in [
        ("timeline.reorder", json!({"feature": "Fourth"}), "give one of `position`, `after` or `before`"),
        ("timeline.reorder", json!({"feature": "Fourth", "position": 1, "after": "First"}), "give one of"),
        ("timeline.reorder_many", json!({"features": ["Fourth"], "after": "First", "before": "First"}), "give one of"),
        ("timeline.move_many", json!({"features": ["Fourth"], "position": 0, "before": "X"}), "give one of"),
        ("timeline.reorder", json!({"feature": "Fourth", "after": "Fourth"}), "`after` names Fourth, which this call moves"),
        ("timeline.reorder_many", json!({"features": ["X", "Fourth"], "before": "Fourth"}), "`before` names Fourth, which this call moves"),
        ("timeline.move_many", json!({"groups": [folder], "after": "Third"}), "`after` names Third, which this call moves"),
        ("timeline.reorder", json!({"feature": "Fourth", "after": "Nope"}), "Nope"),
        ("timeline.reorder_many", json!({"features": ["Fourth"], "before": 999}), "no feature `999`"),
        ("timeline.move_many", json!({"features": ["Fourth"], "after": null}), "`after` must be an id or name"),
        ("timeline.reorder", json!({"feature": "Fourth", "before": true}), "`before` must be an id or name"),
        // An anchor inside a folder is no new rule: a move that splits the folder is refused.
        ("timeline.reorder", json!({"feature": "First", "after": "Second"}), "contiguous"),
    ] {
        let e = s.execute(id, &params).unwrap_err().to_string();
        assert!(e.contains(message), "{id} {params}: {e}");
        assert_eq!(s.doc, before, "{id} {params}");
    }
}

#[test]
fn timeline_keys_distinguish_numeric_names_from_ids() {
    let mut s = four_boxes();
    let id = s.doc.find_feature("Second").unwrap().id;
    let named = s.doc.find_feature("Third").unwrap().id;
    let key = id.to_string();
    run(&mut s, "timeline.rename", json!({"feature": named, "name": key}));

    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": key}))["id"], named);
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": id}))["id"], id);
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": named.to_string()}))["id"], named);
    assert_eq!(run(&mut s, "timeline.copy", json!({"features": [key, id]}))["copied"], json!(["Second", key]));

    // Resolve the whole request before deleting: a repeated name must not turn into an id
    // after the first deletion removes the feature with that name.
    assert_eq!(run(&mut s, "timeline.delete", json!({"features": [key, key]}))["deleted"], json!([named]));
    assert!(s.doc.feature(id).is_some());
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "selection.delete", json!({"items": [Sel::Feature { id }]}));
    assert!(s.doc.feature(id).is_none());
    assert!(s.doc.feature(named).is_some());
}

#[test]
fn timeline_keys_prefer_exact_case_and_refuse_an_ambiguous_fallback() {
    let mut s = four_boxes();
    let second = s.doc.find_feature("Second").unwrap().id;
    let third = s.doc.find_feature("Third").unwrap().id;
    run(&mut s, "timeline.rename", json!({"feature": third, "name": "second"}));

    let before = s.doc.clone();
    let error = s.execute("timeline.delete", &json!({"features": ["First", "SECOND"]})).unwrap_err().to_string();
    assert!(error.contains("ambiguous"), "{error}");
    assert_eq!(s.doc, before);
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Second"}))["id"], second);
    assert_eq!(run(&mut s, "timeline.suppress", json!({"feature": "second"}))["feature"], third);
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "FIRST"}))["name"], "First");
}

/// `timeline.group` without `parent` makes the folder inside the innermost folder that holds all
/// it is given; at the top level it would split that folder, and was refused (#35975). `null` is
/// the top level, and a refusal names the folder that would be split.
#[test]
fn a_folder_of_features_inside_a_folder_nests_there() {
    let mut s = four_boxes();
    let ids: Vec<u64> = s.doc.features.iter().map(|feature| feature.id).collect();
    let held = |s: &Session, id: ObjectId| {
        let folder = s.doc.timeline_groups.iter().find(|folder| folder.id == id).unwrap();
        (folder.parent, folder.features.clone())
    };
    let outer = new_folder(&mut s, json!({"name": "Outer", "features": ids}));
    assert_eq!(held(&s, outer), (None, ids.clone()), "features in no folder: the top level");

    let before = s.doc.clone();
    let undo = s.undo.len();
    let error = s.execute("timeline.group", &json!({"features": ["Second", "Third"], "parent": null})).unwrap_err().to_string();
    assert!(error.contains("would split timeline folder `Outer`"), "{error}");
    assert_eq!((&s.doc, s.undo.len()), (&before, undo), "a refused folder changes nothing");

    let made = run(&mut s, "timeline.group", json!({"name": "Inner", "features": ["Second", "Third"]}));
    let inner = ObjectId::from_json(&made["group"]).unwrap();
    assert_eq!(made["parent"], json!(outer), "the reply names the folder it went in");
    assert_eq!(held(&s, inner), (Some(outer), vec![ids[1], ids[2]]));
    assert_eq!(held(&s, outer), (None, vec![ids[0], ids[3]]));
    assert_eq!(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().timeline_groups, s.doc.timeline_groups);

    // One feature of the inner folder goes in that one; one of each folder, in the outer one.
    let deepest = new_folder(&mut s, json!({"features": ["Third"]}));
    assert_eq!(held(&s, deepest), (Some(inner), vec![ids[2]]));
    run(&mut s, "edit.undo", json!({}));
    let across = new_folder(&mut s, json!({"features": ["Third", "Fourth"]}));
    assert_eq!(held(&s, across), (Some(outer), vec![ids[2], ids[3]]));
    assert_eq!(held(&s, inner), (Some(outer), vec![ids[1]]));
    run(&mut s, "edit.undo", json!({}));

    // All a folder's features: a folder inside it that holds them. A folder: one around it, there.
    let whole = new_folder(&mut s, json!({"features": ["Second", "Third"]}));
    assert_eq!((held(&s, whole), held(&s, inner)), ((Some(inner), vec![ids[1], ids[2]]), (Some(outer), vec![])));
    run(&mut s, "edit.undo", json!({}));
    let around = new_folder(&mut s, json!({"groups": [inner]}));
    assert_eq!((held(&s, around).0, held(&s, inner).0), (Some(outer), Some(around)));
    run(&mut s, "edit.undo", json!({}));

    // The features at a folder's end can still leave it for the top level.
    let out = new_folder(&mut s, json!({"features": ["Fourth"], "parent": null}));
    assert_eq!(held(&s, out), (None, vec![ids[3]]));
    assert_eq!(held(&s, outer), (None, vec![ids[0]]));

    // Features that are not next to each other are refused as before, not as a split.
    let error = s.execute("timeline.group", &json!({"name": "Gap", "features": ["First", "Third"]})).unwrap_err().to_string();
    assert!(error.contains("`Gap` must contain one contiguous run"), "{error}");
}

/// `timeline.delete {groups}` deletes a folder with its features and nested folders in one undo
/// step; other folders and features stay, and `timeline.ungroup` still keeps the features (#7219).
#[test]
fn timeline_delete_takes_a_folder_with_its_features_and_nested_folders() {
    let mut s = four_boxes();
    let outer = new_folder(&mut s, json!({"name": "Outer", "features": ["Second"]}));
    let inner = new_folder(&mut s, json!({"name": "Inner", "features": ["Third"], "parent": outer}));
    let keep = new_folder(&mut s, json!({"name": "Keep", "features": ["Fourth"]}));
    let before = s.doc.clone();

    let out = run(&mut s, "timeline.delete", json!({"groups": [outer]}));
    assert_eq!(feature_names(&s), ["First", "Fourth"]);
    assert_eq!(out["groups"], json!([outer, inner]), "{out}");
    assert_eq!(s.doc.timeline_groups.iter().map(|group| group.id).collect::<Vec<_>>(), [keep], "the nested folder goes too");
    assert_eq!(s.model.state().bodies.len(), 2);
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.timeline_groups, s.doc.timeline_groups);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.features, before.features, "one undo step brings the features back");
    assert_eq!(s.doc.timeline_groups, before.timeline_groups, "and the folders, nested as they were");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(feature_names(&s), ["First", "Fourth"]);
    run(&mut s, "edit.undo", json!({}));

    // A folder and a feature outside it in one delete; an empty folder goes on its own.
    run(&mut s, "timeline.delete", json!({"groups": [inner], "features": ["First"]}));
    assert_eq!(feature_names(&s), ["Second", "Fourth"]);
    assert_eq!(s.doc.timeline_groups.iter().map(|group| group.name.as_str()).collect::<Vec<_>>(), ["Outer", "Keep"]);
    let empty = new_folder(&mut s, json!({"name": "Empty"}));
    assert_eq!(run(&mut s, "timeline.delete", json!({"groups": [empty]}))["deleted"], json!([]));
    assert!(!s.doc.timeline_groups.iter().any(|group| group.id == empty));

    let before = s.doc.clone();
    for bad in [json!({"groups": [999_999]}), json!({"groups": ["Outer"]}), json!({"groups": 3}), json!({"groups": []})] {
        assert!(s.execute("timeline.delete", &bad).is_err(), "{bad}");
        assert_eq!(s.doc, before, "{bad}: a refused delete changes nothing");
    }
}

/// A plane made on a part's origin, a sketch on that plane and the extrude of the sketch stay in
/// the design when the part is deleted, and fail. The reply names them, as `timeline.delete` and
/// `selection.delete` name what they leave failing; a delete that breaks nothing names none.
#[test]
fn component_delete_names_the_features_it_leaves_failing() {
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    let (part, occurrence) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Blk"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "construct.plane.offset", json!({"base": format!("o:{occurrence}/origin/XY"), "offset": 2, "name": "OnPart"}));
    run(&mut s, "sketch.create", json!({"plane": "OnPart", "name": "SkP"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 4, "operation": "new", "body_name": "Pin"}));
    let spare = run(&mut s, "component.create", json!({"name": "Spare", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Cube"}));
    run(&mut s, "component.activate", json!({"component": 0}));

    let reply = run(&mut s, "component.delete", json!({"component": spare}));
    assert!(reply.get("failing").is_none(), "{reply}");
    run(&mut s, "edit.undo", json!({}));

    let reply = run(&mut s, "component.delete", json!({"component": part}));
    let failing: Vec<&str> = reply["failing"].as_array().unwrap().iter().map(|f| f["feature"].as_str().unwrap()).collect();
    assert_eq!(failing, ["OnPart", "SkP", "Extrude1"], "{reply}");
    assert!(reply["failing"].as_array().unwrap().iter().all(|f| f["error"].as_str().is_some_and(|e| !e.is_empty())), "{reply}");
}

/// `component.delete` takes a list: the components go together with one evaluation of the design,
/// as one does, and leave it as deleting them one at a time does; one undo brings them all back.
/// A call for each evaluated a large design again every time. A list with an entry that can't go
/// deletes nothing.
#[test]
fn component_delete_takes_a_list_and_evaluates_the_design_once() {
    // Four parts with a box each, the last one inside the third.
    let design = || {
        let mut s = Session::default();
        let mut parts = Vec::new();
        for i in 0..4 {
            if i < 3 {
                run(&mut s, "component.activate", json!({"component": 0}));
            }
            parts.push(run(&mut s, "component.create", json!({"name": format!("Part {i}")}))["component"].as_u64().unwrap());
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [i * 10, 0, 0]}));
        }
        run(&mut s, "component.activate", json!({"component": 0}));
        (s, parts)
    };
    let (mut one, parts) = design();
    let before = one.evaluation_count();
    run(&mut one, "component.delete", json!({"component": parts[0]}));
    let for_one = one.evaluation_count() - before;

    let (mut together, parts) = design();
    let (whole, undo) = (together.doc.clone(), together.undo.len());
    for refused in [json!({"components": [parts[0], "Nope"]}), json!({"components": [parts[0], 0]}), json!({"components": []})] {
        assert!(together.execute("component.delete", &refused).is_err(), "{refused}");
        assert!(*together.doc == *whole && together.undo.len() == undo, "{refused}: a refused delete changes nothing");
    }
    let before = together.evaluation_count();
    let reply = run(&mut together, "component.delete", json!({"components": [parts[0], "Part 2", parts[3], parts[0]]}));
    assert_eq!(together.evaluation_count() - before, for_one, "three components, one evaluation");
    let mut deleted: Vec<u64> = reply["deleted"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
    deleted.sort_unstable();
    assert_eq!(deleted, [parts[0], parts[2], parts[3]], "{reply}");
    assert_eq!(reply["features"].as_array().map(Vec::len), Some(3), "{reply}");

    let (mut apart, parts) = design();
    for c in [parts[0], parts[2]] {
        run(&mut apart, "component.delete", json!({"component": c}));
    }
    assert!(*together.doc == *apart.doc, "the same design as deleting them one at a time");
    assert_eq!(together.undo.len(), undo + 1, "one undo step");
    run(&mut together, "edit.undo", json!({}));
    assert!(*together.doc == *whole, "one undo brings them all back");
}

/// #24529: deleting a component takes the timeline folders it leaves empty, a folder holding
/// only such a folder too, in the same undo step; a folder that keeps a feature, and one the user
/// made empty, stay.
#[test]
fn component_delete_takes_the_timeline_folders_it_empties() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"name": "Base", "corner": [0, 0, -20], "length": 10, "width": 10, "height": 10}));
    let keep = new_folder(&mut s, json!({"name": "Keep", "features": ["Base"]}));
    let empty = new_folder(&mut s, json!({"name": "Empty"}));
    run(&mut s, "component.create", json!({"name": "Part A", "activate": true}));
    run(&mut s, "solid.box", json!({"name": "Box A", "corner": [0, 0, 0], "length": 20, "width": 20, "height": 10}));
    run(&mut s, "solid.box", json!({"name": "Box B", "corner": [30, 0, 0], "length": 20, "width": 20, "height": 10}));
    let outer = new_folder(&mut s, json!({"name": "Parts", "features": ["Box A", "Box B"]}));
    let folder = new_folder(&mut s, json!({"name": "Part A folder", "features": ["Box A", "Box B"], "parent": outer}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let folders = |s: &Session| s.doc.timeline_groups.iter().map(|g| g.id).collect::<Vec<_>>();
    assert_eq!(folders(&s), [keep, empty, outer, folder]);
    let before = s.doc.clone();

    run(&mut s, "component.delete", json!({"component": "Part A"}));
    assert_eq!(feature_names(&s), ["Base"]);
    assert_eq!(folders(&s), [keep, empty], "the emptied folder and the one around it go; Keep and Empty stay");
    assert!(s.execute("timeline.inspect", &json!({"group": folder})).is_err(), "the folder is gone");

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.features, before.features, "one undo brings the features back");
    assert_eq!(s.doc.timeline_groups, before.timeline_groups, "and their folders, nested as they were");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(folders(&s), [keep, empty]);
}

/// `timeline.suppress {groups}` suppresses every feature of a folder and its nested folders in
/// one undo step, toggles like several features do, and works with the marker inside the
/// folder (#7219).
#[test]
fn timeline_suppress_takes_a_folder_with_its_nested_folders() {
    let mut s = four_boxes();
    let outer = run(&mut s, "timeline.group", json!({"name": "Outer", "features": ["Second"]}))["group"].as_u64().unwrap();
    run(&mut s, "timeline.group", json!({"name": "Inner", "features": ["Third"], "parent": outer}));
    let suppressed = |s: &Session| s.doc.features.iter().filter(|feature| feature.suppressed).map(|feature| feature.name.clone()).collect::<Vec<_>>();

    let out = run(&mut s, "timeline.suppress", json!({"groups": [outer]}));
    assert_eq!(out["suppressed"], true);
    assert_eq!(out["groups"], json!([outer]));
    assert_eq!(suppressed(&s), ["Second", "Third"]);
    assert_eq!(s.model.state().bodies.len(), 2);
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.features, s.doc.features);
    run(&mut s, "edit.undo", json!({}));
    assert!(suppressed(&s).is_empty(), "one undo step");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(suppressed(&s), ["Second", "Third"]);

    // Toggle: all suppressed, so all come back; with one of them active, all are suppressed.
    run(&mut s, "timeline.suppress", json!({"groups": [outer]}));
    assert!(suppressed(&s).is_empty());
    run(&mut s, "timeline.suppress", json!({"feature": "Third"}));
    run(&mut s, "timeline.suppress", json!({"groups": [outer]}));
    assert_eq!(suppressed(&s), ["Second", "Third"]);
    run(&mut s, "timeline.suppress", json!({"groups": [outer], "suppressed": false, "features": ["Fourth"]}));
    assert!(suppressed(&s).is_empty(), "an explicit state, with a feature outside the folder as well");

    // The marker between the folder's features: the folder is suppressed all the same, and the
    // marker stays where it was.
    run(&mut s, "timeline.roll_to", json!({"feature": "Second"}));
    assert_eq!(s.doc.marker, Some(2));
    run(&mut s, "timeline.suppress", json!({"groups": [outer], "suppressed": true}));
    assert_eq!(suppressed(&s), ["Second", "Third"]);
    assert_eq!(s.doc.marker, Some(2));
    assert_eq!(s.model.state().bodies.len(), 1, "only First is before the marker and not suppressed");

    let empty = run(&mut s, "timeline.group", json!({"name": "Empty"}))["group"].as_u64().unwrap();
    let before = s.doc.clone();
    for bad in [json!({"groups": [empty]}), json!({"groups": [999_999]}), json!({"groups": [outer], "suppressed": "yes"})] {
        assert!(s.execute("timeline.suppress", &bad).is_err(), "{bad}");
        assert_eq!(s.doc, before, "{bad}: a refused suppress changes nothing");
    }
}

/// A field the feature's definition doesn't have is refused with the fields it does have,
/// instead of reporting success and changing nothing (#1491).
#[test]
fn edit_refuses_unknown_fields() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 50, "name": "P"}));
    let e = s.execute("timeline.edit", &json!({"feature": "P", "set": {"offset": "-50"}})).unwrap_err().to_string();
    assert!(e.contains("unknown field `offset`") && e.contains("`plane.distance`"), "{e}");
    let e = s.execute("timeline.edit", &json!({"feature": "P", "set": {"plane": {"dist": "-50"}}})).unwrap_err().to_string();
    assert!(e.contains("unknown field `plane.dist`") && e.contains("`plane.distance`"), "{e}");
    let def = run(&mut s, "timeline.inspect", json!({"feature": "P"}))["definition"].clone();
    assert_eq!(def["plane"]["distance"], json!("50"), "nothing changed: {def}");
    // The field it does have edits as before.
    run(&mut s, "timeline.edit", json!({"feature": "P", "set": {"plane": {"distance": "-50"}}}));
    let def = run(&mut s, "timeline.inspect", json!({"feature": "P"}))["definition"].clone();
    assert_eq!(def["plane"]["distance"], json!("-50"), "{def}");

    // Fields the definition leaves out at their default are still fields: `combine: false`
    // and `bodies: []` aren't shown on a feature mirror, and set them as they are.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Base"}));
    run(&mut s, "solid.mirror", json!({"features": ["Base"], "plane": "YZ", "name": "Twin"}));
    run(&mut s, "timeline.edit", json!({"feature": "Twin", "set": {"combine": false, "bodies": []}}));
    run(&mut s, "timeline.edit", json!({"feature": "Twin", "set": {"combine": true}}));
    // An unknown field next to known ones refuses the whole edit.
    let e = s.execute("timeline.edit", &json!({"feature": "Twin", "set": {"combine": false, "flip": true}})).unwrap_err().to_string();
    assert!(e.contains("unknown field `flip`") && e.contains("`combine`") && e.contains("`plane.name`"), "{e}");
    let def = run(&mut s, "timeline.inspect", json!({"feature": "Twin"}))["definition"].clone();
    assert_eq!(def["combine"], json!(true), "{def}");
}

/// The limit on a number is on a number the file stores as a float: a field stored as an integer
/// (an id, a counter such as a frame member's `next_pair`) keeps its large values, an integer given
/// for a coordinate is checked, and a value nested deeper than the check reaches is refused, not
/// left unchecked.
#[test]
fn the_number_limit_leaves_integer_fields_alone_and_refuses_what_it_cannot_reach() {
    use super::refuse_numbers_beyond_the_file as check;
    let before = json!({"next_pair": 5, "x": 1.5, "shape": {"count": 3}});
    let run_check = |set: Value| check(&set, Some(&before), "F", &mut Vec::new(), "timeline.edit").map_err(|e| e.to_string());
    assert!(run_check(json!({"next_pair": 1_000_000_001_u64, "shape": {"count": 4_000_000_000_u64}})).is_ok());
    let e = run_check(json!({"x": 1_000_000_001_u64})).unwrap_err();
    assert!(e.contains("`x`") && e.contains("1e9"), "{e}");
    let e = run_check(json!({"new_field": 1_000_000_001_u64})).unwrap_err();
    assert!(e.contains("`new_field`"), "{e}");
    let mut nested = json!(1e10);
    for _ in 0..40 {
        nested = json!({ "base": nested });
    }
    let e = run_check(json!({ "plane": nested })).unwrap_err();
    assert!(e.contains("nests deeper than a design file holds"), "{e}");
}

/// An edit that puts a number past what a design file holds (1e9 either way) is refused, naming the
/// feature, the field and the number. A feature behind the history marker is not built, so nothing
/// else meets the number: the edit was taken, and the design saved but did not open again. A built
/// feature failed with "expected a string", which does not name the number.
#[test]
fn editing_a_feature_refuses_a_number_a_design_file_cannot_hold() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Base"}));
    run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body", "name": "Other"}));
    run(&mut s, "timeline.rollback", json!({"position": 1}));
    let reopens = |s: &Session| solidcraft_doc::Document::from_json(&s.doc.to_json()).is_ok();
    let saved = s.doc.to_json();
    // Behind the marker: not built, so the number was taken and the saved design did not open.
    let e = s.execute("timeline.edit", &json!({"feature": "Other", "set": {"corner": [1e10, 0, 0]}})).unwrap_err().to_string();
    assert!(e.contains("Other") && e.contains("`corner[0]`") && e.contains("1e10") && e.contains("1e9"), "{e}");
    assert_eq!(s.doc.to_json(), saved, "the refused edit changed nothing");
    // Built: the message names the field and the number, not "expected a string".
    let e = s.execute("timeline.edit", &json!({"feature": "Base", "set": {"height": 1e10}})).unwrap_err().to_string();
    assert!(e.contains("Base") && e.contains("`height`") && e.contains("1e10") && !e.contains("expected a string"), "{e}");
    let e = s.execute("timeline.edit", &json!({"feature": "Other", "set": {"corner": [0, -1e300, 0]}})).unwrap_err().to_string();
    assert!(e.contains("`corner[1]`") && e.contains("-1e300"), "{e}");
    // The limit itself is a number a file holds.
    run(&mut s, "timeline.edit", json!({"feature": "Other", "set": {"corner": [1e9, 0, 0]}}));
    assert!(reopens(&s), "a corner at the limit opens again");
    run(&mut s, "timeline.edit", json!({"feature": "Other", "set": {"corner": [30, 0, 0]}}));
    assert!(reopens(&s));
}

fn checkpoint_plate(s: &mut Session, edges: Value) {
    run(s, "sketch.create", json!({"plane":"XY","name":"Outline"}));
    run(s, "sketch.line", json!({"points":[[0,0],[100,0],[100,40],[60,40],[60,70],[0,70]],"closed":true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch":"Outline","distance":15,"operation":"new_body","name":"Plate","body_name":"Bracket"}));
    run(s, "solid.fillet", json!({"edges":edges,"radius":"5 mm","name":"Corner rounds"}));
}

fn remove_plate_step(s: &mut Session) {
    run(s, "sketch.edit", json!({"sketch":"Outline"}));
    run(s, "sketch.delete", json!({"entities":["l2","l3","l4","l5"]}));
    run(s, "sketch.line", json!({"points":["l1.end",[100,70],"l6.start"]}));
    run(s, "sketch.finish", json!({}));
}

#[test]
fn inspect_pick_replays_an_isolated_prefix_with_the_session_cache_and_validation() {
    use solidcraft_kernel::Validation;
    let mut s = Session::default();
    checkpoint_plate(&mut s, json!([[100, 40, 7]]));
    let marker = s.doc.marker;
    let mut prefix = (*s.doc).clone();
    prefix.marker = Some(2);
    for mode in [Validation::Off, Validation::EachStep, Validation::EachFeature] {
        s.set_validation(mode);
        let model = crate::cmd::pick_history::replay(&s, &prefix);
        assert_eq!(model.validation(), mode);
        assert!(Arc::ptr_eq(&model.cache, &s.model.cache));
        assert!(model.result(2).unwrap().error.is_none());
        assert_eq!(s.doc.marker, marker);
    }
}

#[test]
fn inspect_pick_worker_returns_evidence_without_restoring_the_checkpoint() {
    use crate::browser_ahead::{Mirror, pick_answer, pick_request};
    let mut s = Session::default();
    s.set_validation(solidcraft_kernel::Validation::Off);
    checkpoint_plate(&mut s, json!([[100, 40, 7]]));
    let checkpoint = s.checkpoint();
    remove_plate_step(&mut s);
    let broken = s.checkpoint();
    let original = s.doc.clone();
    let mut worker = Mirror::default();
    let mut p = json!({"feature":"Corner rounds","index":0,"checkpoint":checkpoint,"path":[],"outline":true});
    let request = pick_request(&s, &p).unwrap();
    let reply = worker.answer(&request).unwrap();
    let found = pick_answer(&reply).unwrap();
    let direct = run(&mut s, "timeline.inspect_pick", p.clone());
    assert_eq!(found.checkpoint, checkpoint);
    assert_eq!(direct["name"], found.name);
    assert_eq!(direct["source_feature"], found.source_feature);
    assert_eq!(direct["point_mm"], json!(found.point_mm));
    assert!(found.before.iter().any(|line| line.picked));
    assert!(!found.now.is_empty() && found.now.iter().all(|line| !line.picked));
    assert!(worker.answer(&request[..request.len() - 1]).is_err());
    assert!(pick_answer(&reply[..reply.len() - 1]).is_err());
    p["checkpoint"] = json!(broken);
    assert!(pick_answer(&worker.answer(&pick_request(&s, &p).unwrap()).unwrap()).is_err());
    p["checkpoint"] = json!(s.internal_checkpoint());
    assert!(pick_request(&s, &p).is_err());
    assert!(Arc::ptr_eq(&s.doc, &original));
}

#[test]
fn inspect_pick_uses_the_checkpoint_input_and_leaves_history_alone() {
    let mut s = Session::default();
    let absent = s.checkpoint();
    checkpoint_plate(&mut s, json!([[100, 40, 7], [60, 40, 7], [60, 70, 7], [0, 70, 7]]));
    run(&mut s, "solid.draft", json!({"faces":[[80,40,7],[60,55,7]],"neutral":"XY","angle":"2 deg","name":"Side draft"}));
    let intact = s.checkpoint();
    remove_plate_step(&mut s);
    let broken = s.checkpoint();
    run(&mut s, "timeline.rename", json!({"feature":"Plate","name":"Edited plate"}));
    s.selection = vec![Sel::Feature { id: 2 }];
    let doc = s.doc.clone();
    let snapshot = |s: &Session| (s.revision, s.selection.clone(), s.undo.len(), s.redo.len(), s.checkpoints().collect::<Vec<_>>());
    let saved = snapshot(&s);
    let command = "timeline.inspect_pick";
    for (feature, input, name, x) in [("Corner rounds", "edges", "F2:side:l2|F2:side:l3", 100.0), ("Side draft", "faces", "F2:side:l3", 80.0)] {
        let mut p = json!({"feature":feature,"index":0,"checkpoint":broken,"outline":true});
        assert!(s.execute(command, &p).is_err());
        assert_eq!(snapshot(&s), saved);
        p["checkpoint"] = json!(absent);
        assert!(s.execute(command, &p).is_err());
        assert_eq!(snapshot(&s), saved);
        p["checkpoint"] = json!(intact);
        let hit = run(&mut s, command, p.clone());
        assert_eq!(hit["checkpoint"], intact);
        assert_eq!(hit["input"], input);
        assert_eq!(hit["name"], name);
        assert_eq!(hit["source_feature"], 2);
        let point: [f64; 3] = serde_json::from_value(hit["point_mm"].clone()).unwrap();
        assert!(Vec3::new(point[0], point[1], point[2]).dist(Vec3::new(x, 40.0, 7.0)) < 1e-7);
        assert!(hit["before"].as_array().unwrap().iter().any(|line| line["picked"] == true));
        assert_eq!(s.ahead_for(&[(command.into(), p.clone())]).replies(&[(command.into(), p)]).pop().unwrap().unwrap(), hit);
        assert_eq!(snapshot(&s), saved);
        assert!(Arc::ptr_eq(&s.doc, &doc));
    }
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.feature(2).unwrap().name, "Plate");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.feature(2).unwrap().name, "Edited plate");
}

#[test]
fn inspect_pick_checks_the_slot_and_document_even_when_names_match() {
    let mut s = Session::default();
    checkpoint_plate(&mut s, json!([[100, 40, 7], [0, 0, 7]]));
    let internal = s.internal_checkpoint();
    let checkpoint = s.checkpoint();
    remove_plate_step(&mut s);
    let cmd = "timeline.inspect_pick";
    let p = json!({"feature":"Corner rounds","index":0,"checkpoint":checkpoint});
    let hit = run(&mut s, cmd, p.clone());
    assert_eq!(hit["index"], 0);
    assert!(hit.get("before").is_none() && hit.get("now").is_none());
    assert_eq!(crate::cmd::pick_history::checkpoints(&s).collect::<Vec<_>>(), vec![checkpoint]);
    assert!(s.execute(cmd, &json!({"feature":"Corner rounds","index":0,"checkpoint":internal})).is_err());
    assert!(s.execute(cmd, &json!({"feature":"Corner rounds","index":0,"checkpoint":checkpoint,"path":null})).is_err());
    for index in [1, 2] {
        assert!(s.execute(cmd, &json!({"feature":"Corner rounds","index":index,"checkpoint":checkpoint})).is_err());
    }
    // An identical solid copied into the same slot by a different producer cannot stand in for the source.
    let id = s.doc.find_feature("Corner rounds").unwrap().id;
    let pos = s.model.results.iter().position(|r| r.id == id).unwrap();
    Arc::make_mut(&mut s.model.results[pos - 1].state).bodies[0].feature += 1000;
    assert!(s.execute(cmd, &p).unwrap_err().to_string().contains("original input body"));
    let identical = Session::new((*s.doc).clone());
    s.replace_design(identical);
    s.refresh();
    assert!(s.execute(cmd, &p).unwrap_err().to_string().contains("user checkpoint"));
}

#[test]
fn inspect_pick_requires_the_same_placed_source() {
    let mut s = Session::default();
    let created = run(&mut s, "component.create", json!({"name":"Part"}));
    let part = created["component"].as_u64().unwrap();
    let first = created["occurrence"].as_u64().unwrap();
    checkpoint_plate(&mut s, json!([[100, 40, 7]]));
    let shift = solidcraft_doc::rigid(Vec3::new(0.0, 0.0, 90.0), Vec3::ZERO, Vec3::Z, 0.0);
    let copy = s.doc_mut().add_occurrence(part, 0, shift).unwrap();
    s.refresh();
    let checkpoint = s.checkpoint();
    remove_plate_step(&mut s);
    let cmd = "timeline.inspect_pick";
    let id = s.doc.features.iter().find(|f| f.name == "Corner rounds").unwrap().id;
    let mut p = json!({"feature":id,"index":0,"checkpoint":checkpoint});
    assert!(s.execute(cmd, &p).is_err(), "two placements need an explicit path");
    p["path"] = json!([]);
    assert!(s.execute(cmd, &p).is_err(), "the root is not the part");
    p["path"] = json!([first]);
    let original = run(&mut s, cmd, p.clone());
    assert_eq!(original["path"], json!([first]));
    assert_eq!(original["point_mm"], json!([100.0, 40.0, 7.0]));
    p["path"] = json!([copy]);
    let hit = run(&mut s, cmd, p.clone());
    assert_eq!(hit["component"], part);
    assert_eq!(hit["source_feature"], original["source_feature"]);
    assert_eq!(hit["path"], json!([copy]));
    assert_eq!(hit["point_mm"], json!([100.0, 40.0, 97.0]));
    s.pending_moves.insert(copy, shift);
    assert!(crate::browser_ahead::pick_request(&s, &p).is_err());
    s.pending_moves.remove(&copy);
    s.doc_mut().occurrences.retain(|o| o.id != copy);
    s.refresh();
    assert!(s.execute(cmd, &p).is_err());
}

/// `timeline.inspect` gives the names a feature follows its picks by in `pick_names`, as the
/// design file stores them and the exported script writes them (#32268). `definition` keeps only
/// what `timeline.edit` changes, and a fillet's and a chamfer's always give `tangent_chain`.
#[test]
fn inspect_gives_the_stored_pick_names_beside_the_definition() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    // Feature 2. The rectangle's lines run l1 (y = 0), l2 (x = 40), l3 (y = 30), l4 (x = 0), so
    // its walls are F2:side:l1 to l4, its far end F2:top, and an edge names its two faces.
    run(&mut s, "solid.extrude", json!({"distance": 10, "name": "Block"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10]], "radius": 2, "name": "Round"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[0, 15, 10]], "distance": 1, "name": "Bevel"}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, 10], "diameter": 4, "name": "Bore"}));
    let inspect = |s: &mut Session, f: &str| run(s, "timeline.inspect", json!({"feature": f}));
    let steps = run(&mut s, "timeline.export_script", json!({}))["script"]["commands"].clone();
    let step = |name: &str| {
        steps
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| &c["params"]["feature"])
            .find(|f| f["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name}"))
    };

    for (feature, edge) in [("Round", "F2:side:l2|F2:top"), ("Bevel", "F2:side:l4|F2:top")] {
        let r = inspect(&mut s, feature);
        let picks = &r["pick_names"];
        assert_eq!(picks["edge_names"], json!([edge]), "{r}");
        assert_eq!(picks["edge_names"], step(feature)["edge_names"], "as the script writes them: {r}");
        assert_eq!(picks["edge_refs"], step(feature)["edge_refs"], "{r}");
        assert_eq!(picks["edge_refs"].as_array().map(Vec::len), Some(1), "{r}");
        assert!(picks.get("face_names").is_none(), "an edge pick stores no face name: {r}");
        assert_eq!(r["definition"]["tangent_chain"], json!(true), "the default is given: {r}");
        for k in ["edge_names", "edge_refs", "face_names"] {
            assert!(r["definition"].get(k).is_none(), "{k} is not in the definition: {r}");
        }
    }

    let bore = inspect(&mut s, "Bore");
    assert_eq!(bore["pick_names"], json!({"face_names": ["F2:top"]}), "{bore}");
    assert_eq!(bore["pick_names"]["face_names"], step("Bore")["face_names"], "{bore}");
    let block = inspect(&mut s, "Block");
    assert!(block.get("pick_names").is_none(), "an extrude from a sketch follows no picked edge or face: {block}");

    // A rolled-back feature gives what it stores, as the script does.
    let round = inspect(&mut s, "Round")["pick_names"].clone();
    run(&mut s, "timeline.roll_to", json!({"feature": "Round"}));
    let rolled = inspect(&mut s, "Bevel");
    assert_eq!(rolled["rolled_back"], json!(true), "{rolled}");
    assert_eq!(rolled["pick_names"]["edge_names"], json!(["F2:side:l4|F2:top"]), "{rolled}");
    assert_eq!(inspect(&mut s, "Round")["pick_names"], round);
}

/// `timeline.inspect` says which bodies each feature made, changed and removed, from the model
/// just before and just after it, as the creating command's reply does (#33876). A join with no
/// `targets` and a fillet or chamfer whose picks name no body store no body in their definition.
/// A rolled-back feature built nothing, so the read leaves the lists out.
#[test]
fn inspect_gives_the_bodies_each_feature_made_changed_and_removed() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "A", "corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "name": "BoxA"}));
    // One body: the fillet by a point alone stores no body.
    run(&mut s, "solid.fillet", json!({"edges": [[10, 0, 20]], "radius": 1, "name": "Lone"}));
    run(&mut s, "solid.box", json!({"body_name": "B", "corner": [100, 0, 0], "length": 20, "width": 20, "height": 20, "name": "BoxB"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    let pad = run(&mut s, "solid.extrude", json!({"distance": 30, "operation": "join", "name": "Pad"}));
    assert_eq!(pad["changed_bodies"], json!(["A"]), "{pad}");
    run(&mut s, "solid.fillet", json!({"edges": [[0, 10, 0], [110, 0, 20]], "radius": 1, "name": "Round"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 10, 0], [110, 20, 20]], "distance": 1, "name": "Bevel"}));
    run(&mut s, "solid.fillet", json!({"edges": [[100, 10, 0]], "radius": 1, "name": "Edge"}));
    let bodies = |s: &mut Session, f: &str| {
        let r = run(s, "timeline.inspect", json!({"feature": f}));
        [&r["created_bodies"], &r["changed_bodies"], &r["removed_bodies"]].map(Clone::clone)
    };
    let none = json!([]);
    for (feature, created, changed) in [
        ("BoxA", json!(["A"]), none.clone()),
        ("Lone", none.clone(), json!(["A"])),
        ("BoxB", json!(["B"]), none.clone()),
        ("Pad", none.clone(), json!(["A"])),
        ("Round", none.clone(), json!(["A", "B"])),
        ("Bevel", none.clone(), json!(["A", "B"])),
        ("Edge", none.clone(), json!(["B"])),
    ] {
        assert_eq!(bodies(&mut s, feature), [created, changed, none.clone()], "{feature}");
    }

    // Rolled back: built nothing, so no lists, while the features before the marker keep theirs.
    run(&mut s, "timeline.roll_to", json!({"feature": "Round"}));
    let rolled = run(&mut s, "timeline.inspect", json!({"feature": "Bevel"}));
    assert_eq!(rolled["rolled_back"], json!(true), "{rolled}");
    for k in ["created_bodies", "changed_bodies", "removed_bodies"] {
        assert!(rolled.get(k).is_none(), "{k}: {rolled}");
    }
    assert_eq!(bodies(&mut s, "Round")[1], json!(["A", "B"]));
}

/// The lists say the same on a reopened design whose file left out one feature's state (#33876):
/// the round is built again, and the box after it keeps its saved state, which holds its own copy
/// of `A`. That copy is another record of the same `A`, so the box still changed nothing, and the
/// round, built again, still changed `A`.
#[test]
fn inspect_gives_the_same_bodies_once_an_earlier_feature_is_built_again_on_opening() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "A", "corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "name": "BoxA"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 0, 20]], "radius": 1, "name": "Lone"}));
    run(&mut s, "solid.box", json!({"body_name": "B", "corner": [100, 0, 0], "length": 20, "width": 20, "height": 20, "name": "BoxB"}));
    let bodies = |s: &mut Session, f: &str| {
        let r = run(s, "timeline.inspect", json!({"feature": f}));
        [&r["created_bodies"], &r["changed_bodies"], &r["removed_bodies"]].map(Clone::clone)
    };
    let fresh: Vec<_> = ["BoxA", "Lone", "BoxB"].map(|f| bodies(&mut s, f)).into();
    assert_eq!(fresh[2], [json!(["B"]), json!([]), json!([])]);
    let mut saved = s.model.saved(&s.doc).unwrap();
    saved.records["features"][1].as_object_mut().unwrap().remove("state");
    let mut reopened = Session::opened(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap(), Some(&saved));
    assert_eq!(reopened.model.last_recomputed, 1, "only the round is built again");
    let again: Vec<_> = ["BoxA", "Lone", "BoxB"].map(|f| bodies(&mut reopened, f)).into();
    assert_eq!(again, fresh);
}

/// `timeline.inspect {features}` reads several features at one state of the design (#33000): each
/// item is what the read of that one feature gives, plus its component (0 for the root), and the
/// reply carries `document.revision`'s identity and revision. An id that names no feature goes
/// to `missing`; a name in the list, and `features` beside `feature`, are refused.
#[test]
fn inspect_reads_several_features_at_one_revision() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "name": "Block"}));
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": 10, "name": "Pin"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let id = |s: &Session, name: &str| s.doc.find_feature(name).unwrap().id;
    let (sketch, block, pin) = (id(&s, "Sketch1"), id(&s, "Block"), id(&s, "Pin"));
    // What the read of one feature gives, with the component the list adds.
    let listed = |s: &mut Session, feature: u64, component: u64| {
        let mut one = run(s, "timeline.inspect", json!({"feature": feature}));
        one["component"] = json!(component);
        one
    };
    let revision = |s: &mut Session| run(s, "document.revision", json!({}));

    let r = run(&mut s, "timeline.inspect", json!({"features": [block, pin]}));
    assert_eq!(r["features"], json!([listed(&mut s, block, 0), listed(&mut s, pin, part)]), "{r}");
    assert_ne!(part, 0);
    assert_eq!(r["missing"], json!([]), "{r}");
    let now = revision(&mut s);
    assert_eq!((&r["document_id"], &r["revision"]), (&now["document_id"], &now["revision"]), "{r}");

    // Every feature, in timeline order.
    let all = run(&mut s, "timeline.inspect", json!({"features": "all"}));
    let order: Vec<(u64, u64)> = s.doc.features.iter().map(|f| (f.id, f.component)).collect();
    let each: Vec<Value> = order.iter().map(|&(f, c)| listed(&mut s, f, c)).collect();
    assert_eq!(all["features"], Value::Array(each), "{all}");
    let order: Vec<u64> = order.into_iter().map(|(f, _)| f).collect();
    assert_eq!(all["features"].as_array().unwrap().iter().map(|f| f["id"].as_u64().unwrap()).collect::<Vec<_>>(), order);
    assert_eq!(all["revision"], r["revision"], "no change, the same state");

    // A change to the design gives a new revision.
    run(&mut s, "timeline.rename", json!({"feature": "Block", "name": "Slab"}));
    let renamed = run(&mut s, "timeline.inspect", json!({"features": [block]}));
    assert_ne!(renamed["revision"], r["revision"], "{renamed}");
    assert_eq!(renamed["revision"], revision(&mut s)["revision"], "{renamed}");

    // A deleted feature is missing, the others are read, each once.
    run(&mut s, "timeline.delete", json!({"feature": pin}));
    let r = run(&mut s, "timeline.inspect", json!({"features": [pin, sketch, pin, sketch]}));
    assert_eq!((r["features"].clone(), r["missing"].clone()), (json!([listed(&mut s, sketch, 0)]), json!([pin])), "{r}");

    // Ids only, and `features` alone.
    for (p, message) in [
        (json!({"features": [sketch, "Slab"]}), "`features` takes feature ids, not names"),
        (json!({"features": [sketch], "feature": sketch}), "give `features` alone, without `feature` or `group`"),
    ] {
        let e = s.execute("timeline.inspect", &p).unwrap_err().to_string();
        assert!(e.contains(message), "{p}: {e}");
    }

    // With the history marker at the start, every feature is read, rolled back. The read of the
    // sketch alone is what it was before the list read existed: no points or curves.
    run(&mut s, "timeline.rollback", json!({"position": 0}));
    let all = run(&mut s, "timeline.inspect", json!({"features": "all"}));
    let items = all["features"].as_array().unwrap();
    assert!(items.len() == s.doc.features.len() && items.iter().all(|f| f["rolled_back"] == json!(true)), "{all}");
    assert_eq!(items[0], listed(&mut s, sketch, 0));
    assert_eq!(
        run(&mut s, "timeline.inspect", json!({"feature": sketch})),
        json!({"definition": {"plane": {"name": "XY", "type": "origin"}}, "design_units": "mm", "error": null, "id": sketch, "inputs": [],
            "name": "Sketch1",
            "omitted": [{"field": "sketch", "what": "the sketch geometry (sketch.inspect; edit it with the sketch commands)"}],
            "rolled_back": true, "suppressed": false, "type": "sketch", "type_name": "Sketch", "warning": null})
    );
}

/// `timeline.edit` changes a feature's definition. Its name, its suppression and the component
/// that holds it are changed by `timeline.rename`, `timeline.suppress` and
/// `component.move_features`, which check what they change; a change to one given in `set` is
/// refused, says which command makes it, and changes nothing. Given at the value it has, as a
/// script that sends back a feature's fields does, it is no change and the edit goes ahead. A
/// 10 mm box is 1000 mm³.
#[test]
fn edit_refuses_the_name_the_suppression_and_the_component() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Base"}));
    run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "name": "Taken"}));
    for (set, field, command) in [
        (json!({"name": "Taken"}), "name", "timeline.rename"),
        (json!({"name": "Fresh"}), "name", "timeline.rename"),
        (json!({"suppressed": true}), "suppressed", "timeline.suppress"),
        (json!({"component": part}), "component", "component.move_features"),
        (json!({"length": "20", "name": "Fresh"}), "name", "timeline.rename"),
    ] {
        let e = s
            .execute("timeline.edit", &json!({"feature": "Base", "set": set}))
            .err()
            .map(|e| e.to_string())
            .unwrap_or_else(|| panic!("{set} was accepted"));
        assert!(e.contains(&format!("`{field}`")) && e.contains(command), "{set}: {e}");
        let base = s.doc.features.iter().find(|f| f.name == "Base").unwrap_or_else(|| panic!("{set} renamed Base"));
        assert!(!base.suppressed && base.component == 0, "{set} changed Base");
        let names: Vec<&str> = s.doc.features.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Base", "Taken"], "{set}");
        let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 2000.0).abs() < 1e-6, "{set}: {volume}");
    }
    // The definition still edits as before, with the three at the values they have.
    run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"length": "20", "name": "Base", "suppressed": false, "component": 0}}));
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 3000.0).abs() < 1e-6, "{volume}");
}

/// The check before a delete (`timeline.dependents`) evaluates on the session's model, so it
/// shares the evaluation cache (#2678): the delete that follows finds the features after the
/// deleted one already computed instead of computing them again. (What it reports is covered by
/// the timeline tests in `tests.rs`.)
#[test]
fn the_dependents_check_leaves_the_delete_its_results() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 10, "name": "Base"}));
    run(&mut s, "solid.box", json!({"corner": [5, 5, 10], "length": 10, "width": 10, "height": 5, "operation": "join", "name": "Boss"}));
    run(&mut s, "solid.cylinder", json!({"base": [40, 10, -1], "radius": 2, "height": 20, "operation": "cut", "name": "Hole"}));
    let report = run(&mut s, "timeline.dependents", json!({"feature": "Boss"}));
    assert_eq!(report, json!({"deleted_with_it": [], "would_fail": []}));
    let hits = |s: &Session| s.model.cache.lock().map(|c| c.hits).unwrap_or(0);
    let before = hits(&s);
    run(&mut s, "timeline.delete", json!({"features": ["Boss"]}));
    assert!(hits(&s) > before, "the delete takes the hole the check computed from the cache");
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - (12000.0 - std::f64::consts::PI * 4.0 * 10.0)).abs() < 1.0, "{volume}");
}

fn suppressed(s: &Session, name: &str) -> bool {
    s.doc.find_feature(name).unwrap().suppressed
}

/// timeline.suppress takes `features: [..]` as timeline.delete does, as one undo step; it used to
/// refuse it ("`feature` must be an id or name").
#[test]
fn suppress_takes_a_list_of_features_as_one_undo_step() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "name": "B"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "name": "C"}));
    let id = |s: &Session, name: &str| s.doc.find_feature(name).unwrap().id;
    let undo = s.undo.len();
    let a = id(&s, "A");
    let r = run(&mut s, "timeline.suppress", json!({"features": [a, "B"], "suppressed": true}));
    assert_eq!(r, json!({"features": [id(&s, "A"), id(&s, "B")], "suppressed": true}));
    assert!(suppressed(&s, "A") && suppressed(&s, "B") && !suppressed(&s, "C"));
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    assert_eq!(s.model.state().bodies.len(), 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(!suppressed(&s, "A") && !suppressed(&s, "B"));
    assert_eq!(s.model.state().bodies.len(), 3);

    // Toggling several: all suppressed unless all already are, then all unsuppressed.
    run(&mut s, "timeline.suppress", json!({"feature": "A"}));
    run(&mut s, "timeline.suppress", json!({"features": ["A", "B", "C"]}));
    assert!(suppressed(&s, "A") && suppressed(&s, "B") && suppressed(&s, "C"));
    run(&mut s, "timeline.suppress", json!({"features": ["A", "B", "C"]}));
    assert!(!suppressed(&s, "A") && !suppressed(&s, "B") && !suppressed(&s, "C"));
    // `feature` and `features` together; a repeat counts once.
    let r = run(&mut s, "timeline.suppress", json!({"feature": "C", "features": ["C", "B"], "suppressed": true}));
    assert_eq!(r["features"], json!([id(&s, "C"), id(&s, "B")]), "{r}");
    assert!(!suppressed(&s, "A") && suppressed(&s, "B") && suppressed(&s, "C"));
    // A single `feature` replies as before.
    let r = run(&mut s, "timeline.suppress", json!({"feature": "C", "suppressed": false}));
    assert_eq!(r, json!({"feature": id(&s, "C"), "suppressed": false}));

    // An unknown feature in the list refuses the whole command, as do no features at all.
    let before = (*s.doc).clone();
    let undo = s.undo.len();
    for bad in [
        json!({"features": ["A", "Nope"], "suppressed": true}),
        json!({"features": []}),
        json!({}),
        json!({"features": [{}]}),
        json!({"features": ["A"], "suppressed": "yes"}),
    ] {
        assert!(s.execute("timeline.suppress", &bad).is_err(), "{bad}");
    }
    assert_eq!(*s.doc, before);
    assert_eq!(s.undo.len(), undo);
    // timeline.delete takes either.
    run(&mut s, "timeline.delete", json!({"feature": "C"}));
    run(&mut s, "timeline.delete", json!({"features": ["B"]}));
    assert!(s.doc.find_feature("B").is_none() && s.doc.find_feature("C").is_none());
}

/// #4302: suppressing a feature that made a counted body (`Body1`) leaves the counted bodies of
/// later features as they were: `Body2` used to become `Body1`, and a Move of `Body2` failed.
#[test]
fn suppressing_a_feature_keeps_later_counted_body_names() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "name": "B"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "name": "C"}));
    run(&mut s, "solid.move", json!({"bodies": ["Body2"], "translate": [0, 30, 0], "name": "Move"}));
    let bodies = |s: &Session| -> Vec<(String, String)> {
        let st = s.model.state();
        st.bodies.iter().map(|b| (b.name.clone(), s.doc.feature(b.feature).map(|f| f.name.clone()).unwrap_or_default())).collect()
    };
    let named = |pairs: &[(&str, &str)]| pairs.iter().map(|(b, f)| (b.to_string(), f.to_string())).collect::<Vec<_>>();
    let works = |s: &Session| s.doc.features.iter().all(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none()));
    let moved = |s: &Session| crate::cmd::inspect::measure_json(s.model.state().body("Body2").unwrap())["bbox"]["min"].clone();
    assert_eq!(bodies(&s), named(&[("Body1", "A"), ("Body2", "B"), ("Body3", "C")]));
    let at = moved(&s);

    run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": true}));
    assert_eq!(bodies(&s), named(&[("Body2", "B"), ("Body3", "C")]));
    assert!(works(&s), "the Move still finds Body2");
    assert_eq!(moved(&s), at, "and still moves B's body");

    // Back again: A takes its number back, the others keep theirs.
    run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": false}));
    assert_eq!(bodies(&s), named(&[("Body1", "A"), ("Body2", "B"), ("Body3", "C")]));
    assert!(works(&s));

    // Several at once: the first one keeps the names of everything after it; undo restores all.
    run(&mut s, "timeline.suppress", json!({"features": ["B", "A"], "suppressed": true}));
    assert_eq!(bodies(&s), named(&[("Body3", "C")]));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(bodies(&s), named(&[("Body1", "A"), ("Body2", "B"), ("Body3", "C")]));
    assert!(works(&s));

    // A body made while A is suppressed does not take A's `Body1`, so it keeps its name once A is
    // back (it used to be `Body1`, then `Body4`).
    run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "name": "D"}));
    assert_eq!(bodies(&s), named(&[("Body2", "B"), ("Body3", "C"), ("Body4", "D")]));
    // Also once the design is opened again with the model its file keeps, which does not keep
    // the names passed by: D computed again from a kept state is still `Body4`.
    let saved = s.model.saved(&s.doc).unwrap();
    let mut reopened = Session::opened(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap(), Some(&saved));
    run(&mut reopened, "timeline.edit", json!({"feature": "D", "set": {"length": "12"}}));
    assert_eq!(bodies(&reopened), named(&[("Body2", "B"), ("Body3", "C"), ("Body4", "D")]));
    run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": false}));
    assert_eq!(bodies(&s), named(&[("Body1", "A"), ("Body2", "B"), ("Body3", "C"), ("Body4", "D")]));
    assert!(works(&s));
}

/// Counted body names are pinned when the body is made, as if the user had renamed it: deleting,
/// reordering or rolling back another feature leaves the other bodies' names alone, and a number
/// a deleted feature held is not handed to the next body.
#[test]
fn counted_body_names_stay_when_the_timeline_changes() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20), ("C", 40)] {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "name": name}));
    }
    run(&mut s, "solid.move", json!({"bodies": ["Body2"], "translate": [0, 30, 0], "name": "Move"}));
    let bodies = |s: &Session| -> Vec<(String, String)> {
        let st = s.model.state();
        st.bodies.iter().map(|b| (b.name.clone(), s.doc.feature(b.feature).map(|f| f.name.clone()).unwrap_or_default())).collect()
    };
    let named = |pairs: &[(&str, &str)]| pairs.iter().map(|(b, f)| (b.to_string(), f.to_string())).collect::<Vec<_>>();
    let works = |s: &Session| s.doc.features.iter().all(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none()));
    // The names are stored on the features as soon as the bodies exist.
    assert_eq!(s.doc.find_feature("B").map(|f| f.body_names.clone()), Some(vec!["Body2".to_string()]));
    assert!(["Body1", "Body2", "Body3"].iter().all(|n| s.doc.reserved_body_names.contains(*n)));

    // Reordering A behind B: every body keeps its number, wherever it comes in the list.
    run(&mut s, "timeline.reorder", json!({"feature": "A", "position": 2, "active": true}));
    let mut reordered = bodies(&s);
    reordered.sort();
    assert_eq!(reordered, named(&[("Body1", "A"), ("Body2", "B"), ("Body3", "C")]));
    assert!(works(&s));
    run(&mut s, "edit.undo", json!({}));

    // Rolled back to before B and forward again.
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    run(&mut s, "timeline.roll_to", json!({"position": "end"}));
    assert_eq!(bodies(&s), named(&[("Body1", "A"), ("Body2", "B"), ("Body3", "C")]));

    // Deleting A: B and C keep their names, so the Move still finds Body2.
    run(&mut s, "timeline.delete", json!({"feature": "A"}));
    assert_eq!(bodies(&s), named(&[("Body2", "B"), ("Body3", "C")]));
    assert!(works(&s), "the Move still finds Body2");

    // The number A held is not handed out again.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "name": "D"}));
    assert_eq!(bodies(&s), named(&[("Body2", "B"), ("Body3", "C"), ("Body4", "D")]));
    // Undo takes the box away, and the number back with it.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "name": "E"}));
    assert_eq!(bodies(&s), named(&[("Body2", "B"), ("Body3", "C"), ("Body4", "E")]));
}

/// Once every feature is deleted no body keeps a number, so the next body is `Body1` again, in a
/// design that was saved and opened in between (#20922).
#[test]
fn deleting_every_body_feature_starts_body_names_again_at_body1() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [x, 0, 0], "name": name}));
    }
    let mut s = Session::opened_at(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap(), None, None);
    run(&mut s, "timeline.delete", json!({"features": ["A", "B"]}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "name": "C"}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, vec!["Body1".to_string()]);
}

/// A design saved before body names were pinned, and saved rolled back, is pinned as it opens
/// for the features after the marker too (#14008): a body made at the marker does not take the
/// number of a later body, so the later bodies keep the names they were saved with and a combine
/// that names them still joins the same bodies.
#[test]
fn counted_body_names_after_the_marker_stay_in_a_design_saved_before_pinning() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20), ("C", 40), ("D", 50)] {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "name": name}));
    }
    run(&mut s, "solid.combine", json!({"target": "Body3", "tools": ["Body4"], "operation": "join", "name": "Join"}));
    // As a file written before names were pinned: no stored names, and rolled back to after A.
    let mut doc = (*s.doc).clone();
    for f in &mut doc.features {
        f.body_names.clear();
    }
    doc.reserved_body_names.clear();
    doc.marker = Some(1);
    let mut s = Session::opened_at(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap(), None, None);
    assert_eq!(s.doc.find_feature("C").map(|f| f.body_names.clone()), Some(vec!["Body3".to_string()]));
    assert!(["Body1", "Body2", "Body3", "Body4"].iter().all(|n| s.doc.reserved_body_names.contains(*n)));
    // Opening changed nothing the user can see: the design is still rolled back, and not dirty.
    assert_eq!(s.doc.marker, Some(1));
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!(!s.is_dirty());
    assert!(s.undo.is_empty());

    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 40, 0], "name": "N"}));
    run(&mut s, "timeline.roll_to", json!({"position": "end"}));
    let st = s.model.state();
    let names: Vec<(String, String)> =
        st.bodies.iter().map(|b| (b.name.clone(), s.doc.feature(b.feature).map(|f| f.name.clone()).unwrap_or_default())).collect();
    let want: Vec<(String, String)> =
        [("Body1", "A"), ("Body5", "N"), ("Body2", "B"), ("Body3", "C")].iter().map(|(b, f)| (b.to_string(), f.to_string())).collect();
    assert_eq!(names, want, "C and D are joined into Body3, N takes a new number");
    assert!(s.doc.features.iter().all(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none())));
}

/// Four plates 100 apart, a joined pattern of the first, then six holes in the third; `skip` leaves
/// a copy out. The design as a file from before #36370 has it: no mark that the pattern stores its
/// names by place.
fn joined_plates_without_the_mark(skip: Value) -> (Session, solidcraft_doc::Document) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
    let row = json!({"features": ["PlateBox"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 100, "join": true, "skip": skip, "name": "Row"});
    run(&mut s, "solid.pattern.rectangular", row);
    let third = s.model.state().bodies[2].name.clone();
    let x = if s.model.state().bodies.len() == 4 { 200 } else { 300 };
    for i in 0..6 {
        let hole =
            json!({"base": [x + 5 + 5 * i, 20, -1], "radius": 1, "height": 10, "operation": "cut", "targets": [third], "name": format!("Hole{i}")});
        run(&mut s, "solid.cylinder", hole);
    }
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let mut doc = (*s.doc).clone();
    assert!(doc.find_feature("Row").is_some_and(|f| f.pattern_names_by_place));
    for f in &mut doc.features {
        f.pattern_names_by_place = false;
    }
    (s, doc)
}

fn opened_with_marker(doc: &solidcraft_doc::Document, marker: usize) -> Session {
    let mut doc = doc.clone();
    doc.marker = Some(marker);
    Session::opened_at(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap(), None, None)
}

/// Every body's name and volume, in the order the model holds them.
fn names_and_volumes(s: &mut Session) -> Vec<(String, i64)> {
    let m = run(s, "inspect.measure", json!({}));
    let of = |b: &Value| (b["name"].as_str().unwrap().to_string(), (b["volume_mm3"].as_f64().unwrap() * 1000.0).round() as i64);
    m["bodies"].as_array().unwrap().iter().map(of).collect()
}

/// #38967: a rolled-back design with a joined pattern from before its names were marked as stored
/// by place is marked as it opens, and nothing past the marker is evaluated for that. Rolled to
/// the end, every body has the name and the volume it had when the design was saved.
#[test]
fn marking_a_joined_patterns_names_as_a_design_opens_evaluates_nothing_past_the_marker() {
    for skip in [json!([]), json!([2])] {
        let (mut whole, doc) = joined_plates_without_the_mark(skip.clone());
        let cached = |s: &Session| s.model.cache.lock().map(|c| c.len()).unwrap_or(0);
        let mut marked = doc.clone();
        for f in marked.features.iter_mut().filter(|f| f.name == "Row") {
            f.pattern_names_by_place = true;
        }
        let nothing_pinned = cached(&opened_with_marker(&marked, 2));
        let mut s = opened_with_marker(&doc, 2);
        let built = cached(&s).saturating_sub(nothing_pinned);
        assert!(built < 6, "skip {skip}: {built} results built past the marker");
        assert!(s.doc.find_feature("Row").is_some_and(|f| f.pattern_names_by_place), "skip {skip}");
        assert_eq!(s.doc.marker, Some(2));
        assert!(!s.is_dirty());

        run(&mut s, "timeline.roll_to", json!({"position": "end"}));
        assert_eq!(names_and_volumes(&mut s), names_and_volumes(&mut whole), "skip {skip}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "skip {skip}: {:?}", s.model.results);
    }
}

/// The names past the marker are still pinned as the design opens when they need it: those of a
/// body whose name is missing, and those of a joined pattern without the mark, beside another one
/// before the marker (#38967).
#[test]
fn opening_a_rolled_back_design_still_pins_the_names_that_need_it() {
    let (mut s, _) = joined_plates_without_the_mark(json!([2]));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [0, 100, 0], "name": "SmallBox", "body_name": "Small"}));
    let row = json!({"features": ["SmallBox"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 50, "join": true, "skip": [2], "name": "SmallRow"});
    run(&mut s, "solid.pattern.rectangular", row);
    let names = |s: &Session, f: &str| s.doc.find_feature(f).map(|f| (f.body_names.clone(), f.pattern_names_by_place)).unwrap();
    let small_row = names(&s, "SmallRow");
    assert!(small_row.1, "{small_row:?}");

    let mut unmarked = (*s.doc).clone();
    for f in &mut unmarked.features {
        f.pattern_names_by_place = false;
    }
    let opened = opened_with_marker(&unmarked, 2);
    assert!(names(&opened, "Row").1);
    assert_eq!(names(&opened, "SmallRow"), small_row);

    let mut unnamed = (*s.doc).clone();
    for f in &mut unnamed.features {
        f.pattern_names_by_place &= f.name != "Row";
        if f.name == "SmallBox" {
            f.body_names.clear();
        }
    }
    let opened = opened_with_marker(&unnamed, 2);
    let small = names(&opened, "SmallBox");
    assert!(names(&opened, "Row").1 && small.0.iter().any(|n| !n.is_empty()), "{small:?}");
    assert_eq!(small, names(&opened_with_marker(&unnamed, unnamed.features.len()), "SmallBox"));
    assert_eq!(opened.doc.marker, Some(2));
}

/// Pinning reads each feature's bodies once and keeps them with the state it read them from;
/// the names it pins and reserves, and the fingerprints it leaves, are those of reading every
/// feature's bodies again: random boxes (named and counted), moves, suppressions, deletions,
/// reorders, undo and redo, against a session that forgets what it read before every command and
/// against fingerprinting the whole timeline again.
#[test]
fn pinning_with_the_bodies_it_read_before_pins_as_reading_them_again() {
    let (mut kept, mut fresh) = (Session::default(), Session::default());
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for step in 0..60 {
        let features: Vec<String> = kept.doc.features.iter().map(|f| f.name.clone()).collect();
        let counted: Vec<String> = kept.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        let pick = |names: &[String], k: usize| names.get(k % names.len().max(1)).cloned().unwrap_or_default();
        let x = 15 * step;
        let (id, params) = match next(9) {
            _ if features.len() < 3 => ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})),
            0 | 1 => ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})),
            2 => ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": format!("Named {step}")})),
            3 => ("solid.move", json!({"bodies": [pick(&counted, next(64))], "translate": [0, 5, 0]})),
            4 => ("timeline.suppress", json!({"feature": pick(&features, next(64)), "suppressed": next(2) == 0})),
            5 => ("timeline.delete", json!({"feature": pick(&features, next(64))})),
            6 => ("timeline.reorder", json!({"feature": pick(&features, next(64)), "position": next(features.len()), "active": true})),
            7 => ("edit.undo", json!({})),
            _ => ("edit.redo", json!({})),
        };
        fresh.made_bodies.clear();
        let (a, b) = (kept.execute(id, &params), fresh.execute(id, &params));
        assert_eq!(a.is_ok(), b.is_ok(), "step {step}: {id} {params}");
        assert_eq!(kept.doc.to_json(), fresh.doc.to_json(), "step {step}: {id} {params}");
        // The fingerprints match the design as fingerprinting the whole timeline again makes them
        // match it: evaluating it again reuses the same results (all, as a rule; the others are
        // computed or taken from the cache the copies share).
        let again = |model: &solidcraft_doc::Model| {
            let mut m = model.clone();
            m.evaluate(&kept.doc);
            m.last_recomputed + m.last_restored
        };
        let mut full = kept.model.clone();
        full.refingerprint(&kept.doc);
        assert_eq!(again(&kept.model), again(&full), "step {step}: {id} {params}");
        assert_eq!(again(&kept.model), again(&fresh.model), "step {step}: {id} {params}");
    }
    assert!(kept.doc.features.len() > 5 && !kept.doc.reserved_body_names.is_empty());
}

/// The value at a dotted path of a definition.
fn dotted<'a>(def: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(def, |v, k| &v[k])
}

/// The lowest Z of the design's first body.
fn low_z(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let min = &m["bodies"][0]["bbox"]["min"];
    min[2].as_f64().or_else(|| min["z"].as_f64()).unwrap_or_else(|| panic!("{m}"))
}

/// timeline.edit takes the dotted keys its unknown-field message lists (`plane.distance`), and
/// numbers for expressions, as the feature commands do; both used to be refused.
#[test]
fn edit_takes_dotted_keys_and_numbers_for_expressions() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 5, "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "name": "Pad"}));
    let def = |s: &mut Session, f: &str| run(s, "timeline.inspect", json!({"feature": f}))["definition"].clone();

    run(&mut s, "timeline.edit", json!({"feature": "S", "set": {"plane.distance": "8 mm"}}));
    assert_eq!(def(&mut s, "S")["plane"]["distance"], json!("8 mm"));
    assert!((low_z(&mut s) - 8.0).abs() < 1e-9);
    // A bare number is mm, as in sketch.create's `offset`.
    run(&mut s, "timeline.edit", json!({"feature": "S", "set": {"plane.distance": 12}}));
    assert_eq!(def(&mut s, "S")["plane"]["distance"], json!("12"));
    assert!((low_z(&mut s) - 12.0).abs() < 1e-9);
    run(&mut s, "timeline.edit", json!({"feature": "S", "set": {"plane": {"distance": 3.5}}}));
    assert_eq!(def(&mut s, "S")["plane"]["distance"], json!("3.5"));
    // The nested form works as before.
    run(&mut s, "timeline.edit", json!({"feature": "S", "set": {"plane": {"distance": "4"}}}));
    assert!((low_z(&mut s) - 4.0).abs() < 1e-9);

    // Every field the unknown-field message lists is accepted as it is written there.
    let e = s.execute("timeline.edit", &json!({"feature": "S", "set": {"plane.dist": "1"}})).unwrap_err().to_string();
    assert!(e.contains("unknown field `plane.dist`") && e.contains("`plane.distance`"), "{e}");
    let e = s.execute("timeline.edit", &json!({"feature": "S", "set": {"nope": "1"}})).unwrap_err().to_string();
    let listed: Vec<&str> = e.split('`').skip(3).step_by(2).collect();
    assert!(listed.contains(&"plane.distance") && listed.contains(&"plane.type"), "{e}");
    // Not the sketch geometry, which timeline.inspect leaves out and the sketch commands edit.
    assert!(!listed.iter().any(|k| k.starts_with("sketch")), "{e}");
    let now = def(&mut s, "S");
    for key in listed {
        let value = dotted(&now, key).clone();
        run(&mut s, "timeline.edit", json!({"feature": "S", "set": {key: value}}));
    }
    assert_eq!(def(&mut s, "S"), now);

    // Numbers on an extrude, also for an expression the definition leaves out.
    run(&mut s, "timeline.edit", json!({"feature": "Pad", "set": {"extent.distance": 20, "extent": {"taper": 0}}}));
    let d = def(&mut s, "Pad");
    assert_eq!((&d["extent"]["distance"], &d["extent"]["taper"]), (&json!("20"), &json!("0")), "{d}");
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 2000.0).abs() < 1e-6, "{volume}");

    // Still refused: a field given twice, unknown dotted fields, a number for a name.
    let before = (*s.doc).clone();
    for (set, says) in [
        (json!({"plane.distance": "1", "plane": {"distance": "2"}}), "given twice"),
        (json!({"plane.wobble": "1"}), "unknown field `plane.wobble`"),
        (json!({"plane.distance.x": "1"}), "set.plane.distance"),
        (json!({"plane.base.name": 5}), "set.plane.base"),
        // The number beside it is fine as given.
        (json!({"plane": {"distance": 7, "base": {"name": 5}}}), "set.plane.base"),
    ] {
        let e = s.execute("timeline.edit", &json!({"feature": "S", "set": set})).unwrap_err().to_string();
        assert!(e.contains(says) && (!says.starts_with("set.") || e.contains("invalid feature")), "{set}: {e}");
    }
    assert_eq!(*s.doc, before);
}

/// #3044: renaming a feature labels it and builds nothing, so it, its undo and its redo evaluate
/// nothing, and leave the model evaluating the renamed design gives (the result's, the sketch's
/// and the construction plane's names). A rename other features follow is evaluated.
#[test]
fn renaming_a_feature_evaluates_nothing() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Shelf"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 6]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 4, "name": "Plate"}));
    let labels = |s: &Session| {
        let st = s.model.state();
        let results: Vec<String> = s.model.results.iter().map(|r| r.name.clone()).collect();
        let sketches: Vec<String> = st.sketches.iter().map(|k| k.name.clone()).collect();
        let planes: Vec<String> = st.construct.iter().map(|c| c.name.clone()).collect();
        (results, sketches, planes)
    };
    for (feature, name) in [("Outline", "Profile"), ("Plate", "Base plate")] {
        s.evaluations = 0;
        run(&mut s, "timeline.rename", json!({"feature": feature, "name": name}));
        assert_eq!(s.evaluations, 0, "renaming {feature} evaluates nothing");
        let mut fresh = Session::new((*s.doc).clone());
        fresh.refresh();
        assert_eq!(labels(&s), labels(&fresh));
        s.refresh();
        assert_eq!(s.model.last_recomputed, 0, "the next evaluation reuses every result");
    }
    let renamed = labels(&s);
    s.evaluations = 0;
    run(&mut s, "edit.undo", json!({}));
    assert!(labels(&s).0.contains(&"Profile".to_string()) && labels(&s).0.contains(&"Plate".to_string()));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(labels(&s), renamed);
    assert_eq!(s.evaluations, 0, "undo and redo of a rename evaluate nothing");
    // A sketch on the plane names it by id (#1134): renaming the plane changes no reference,
    // so it now evaluates nothing — the name follows everywhere without a rebuild.
    run(&mut s, "sketch.create", json!({"plane": "Shelf", "name": "Top"}));
    run(&mut s, "sketch.finish", json!({}));
    s.evaluations = 0;
    run(&mut s, "timeline.rename", json!({"feature": "Shelf", "name": "Ledge"}));
    assert_eq!(s.evaluations, 0, "renaming a plane a sketch is built on evaluates nothing");
    assert!(labels(&s).2.contains(&"Ledge".to_string()));
    // A failed pattern's error quotes its source's name (the seed is keyed by id, #1134, and
    // the error is rendered from the source feature at evaluation): renaming the source is
    // evaluated, so the error names it as an evaluation does.
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Base plate"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 10, "name": "Copies"}));
    let copies = s.doc.find_feature("Copies").unwrap().id;
    let top = s.doc.find_feature("Top").unwrap().id;
    if let Some(solidcraft_doc::FeatureKind::Pattern { features, .. }) = s.doc_mut().feature_mut(copies).map(|f| &mut f.kind) {
        *features = vec![top.into()];
    }
    s.refresh();
    let failed = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>();
    assert!(failed(&s).iter().any(|e| e.contains("Top")), "{:?}", failed(&s));
    s.evaluations = 0;
    run(&mut s, "timeline.rename", json!({"feature": "Top", "name": "Lid sketch"}));
    assert!(s.evaluations > 0, "a later error quotes the old name");
    assert!(failed(&s).iter().any(|e| e.contains("Lid sketch")), "{:?}", failed(&s));
    let mut fresh = Session::new((*s.doc).clone());
    fresh.refresh();
    assert_eq!(failed(&s), failed(&fresh));
}

/// #4353: a construction plane is also used outside the features: by a sketch's projection of
/// it, a canvas placed on it and the hidden list. Renamed, it stays the plane of each, and undo
/// takes the old name back. The projection keeps the plane by its id (#28953).
#[test]
fn renaming_a_plane_keeps_its_projections_canvases_and_hidden_state() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Shelf"}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": -30, "name": "Guide"}));
    run(&mut s, "browser.visibility", json!({"items": ["Guide"], "visible": false}));
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend([0, 0, 0, 4, 0, 0, 0, 2, 8, 6, 0, 0, 0, 0, 0, 0, 0]);
    run(&mut s, "canvas.insert", json!({"path": crate::tests::image_file(&png), "plane": "Shelf", "width": 40}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.project", json!({"refs": [{"plane": "Shelf"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let plane_link = |s: &Session| match &s.doc.find_feature("Profile").unwrap().kind {
        solidcraft_doc::FeatureKind::Sketch { sketch, .. } => match &sketch.links[0].source {
            solidcraft_sketch::LinkSource::ConstructionPlane { feature } => s.doc.feature_label(*feature),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let canvas_plane = |s: &Session| s.doc.canvases[0].plane.clone();
    let projected_z = |s: &mut Session| {
        let r = run(s, "sketch.inspect", json!({"sketch": "Profile"}));
        r["points"].as_array().unwrap().iter().find(|p| p["link"] == "j1").unwrap()["world"][2].as_f64().unwrap()
    };
    let warnings = |s: &Session| s.model.results.iter().filter_map(|r| r.warning.clone()).collect::<Vec<_>>();
    // The canvas keeps its plane by id (#1134): the rename leaves the reference alone.
    let shelf = s.doc.find_feature("Shelf").unwrap().id;
    run(&mut s, "select.set", json!({"items": [{"type": "plane", "name": "Shelf"}]}));
    run(&mut s, "timeline.rename", json!({"feature": "Shelf", "name": "Ledge"}));
    run(&mut s, "timeline.rename", json!({"feature": "Guide", "name": "Rail"}));
    assert_eq!(plane_link(&s), "Ledge");
    assert_eq!(canvas_plane(&s), solidcraft_doc::PlaneRef::Construction { feature: shelf.into(), placement: None });
    assert_eq!(s.visibility.hidden_origin, ["Rail"]);
    assert_eq!(s.selection, [Sel::Plane { name: "Ledge".into(), feature: None }]);
    assert!(warnings(&s).is_empty(), "{:?}", warnings(&s));
    // The projection follows the renamed plane.
    run(&mut s, "timeline.edit", json!({"feature": "Ledge", "set": {"plane.distance": "35"}}));
    assert!((projected_z(&mut s) - 35.0).abs() < 1e-9);
    assert!(warnings(&s).is_empty(), "{:?}", warnings(&s));
    // Undo takes the old name back everywhere in the design, and the sketch finds it again.
    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(plane_link(&s), "Shelf");
    assert_eq!(canvas_plane(&s), solidcraft_doc::PlaneRef::Construction { feature: shelf.into(), placement: None });
    assert_eq!(s.visibility.hidden_origin, ["Guide"], "the hidden plane stays hidden");
    assert!(warnings(&s).is_empty(), "{:?}", warnings(&s));
    assert!((projected_z(&mut s) - 20.0).abs() < 1e-9);
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.visibility.hidden_origin, ["Rail"]);
    assert_eq!(plane_link(&s), "Ledge");
}

/// #6186: a reorder evaluates the design once. The model the move was checked on is the one the
/// session keeps, so setting the reordered design finds every result ready: nothing is
/// recomputed or taken from the cache again. The same for `timeline.reorder_many`, whose check
/// starts from the session's results rather than an empty model.
#[test]
fn a_reorder_keeps_the_model_it_was_checked_on() {
    let mut s = Session::default();
    for i in 0..4 {
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5 + i, "corner": [i * 10, 0, 0], "operation": "new"}));
    }
    let bodies = |s: &Session| s.model.state().bodies.len();
    run(&mut s, "timeline.reorder", json!({"feature": "Box2", "position": 0}));
    assert_eq!((s.model.last_recomputed, s.model.last_restored), (0, 0), "the checked model was kept");
    assert_eq!(s.doc.features.first().map(|f| f.name.as_str()), Some("Box2"));
    assert_eq!(bodies(&s), 4);
    run(&mut s, "timeline.reorder_many", json!({"features": ["Box4"], "position": 2}));
    assert_eq!((s.model.last_recomputed, s.model.last_restored), (0, 0), "the checked model was kept");
    assert_eq!(s.doc.features.get(2).map(|f| f.name.as_str()), Some("Box4"));
    // The kept model is the design's: evaluating it from scratch gives the same bodies.
    let mut fresh = solidcraft_doc::Model::new();
    fresh.evaluate(&s.doc);
    assert_eq!(fresh.state().bodies.len(), bodies(&s));
}

/// #18107: Invert Selection swaps faces for the other faces of their body, edges for the other
/// edges of theirs, and bodies for the other shown bodies. A body selected with some of its faces
/// inverts inside it; items of other kinds stay; nothing to invert is refused. No undo step.
#[test]
fn select_invert_swaps_each_kind_within_its_body_and_keeps_history() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20), ("C", 40)] {
        run(&mut s, "solid.box", json!({"corner":[x,0,0],"length":10,"width":10,"height":10,"body_name":name}));
    }
    let history = (s.undo.len(), s.redo.len());
    let faces = |s: &Session, body: &str| -> Vec<usize> {
        s.selection
            .iter()
            .filter_map(|x| match x {
                Sel::Face { body: b, index, .. } if b == body => Some(*index),
                _ => None,
            })
            .collect()
    };
    // Two faces of A: the other four.
    run(&mut s, "select.set", json!({"items":[{"type":"face","body":"A","index":0},{"type":"face","body":"A","index":3}]}));
    run(&mut s, "select.invert", json!({}));
    assert_eq!(faces(&s, "A"), [1, 2, 4, 5]);
    assert_eq!(s.selection.len(), 4, "only faces of A");
    // Inverting again gives the first two back.
    run(&mut s, "select.invert", json!({}));
    assert_eq!(faces(&s, "A"), [0, 3]);
    // One edge of B: the other eleven.
    run(&mut s, "select.set", json!({"items":[{"type":"edge","body":"B","index":5}]}));
    run(&mut s, "select.invert", json!({}));
    assert_eq!(s.selection.len(), 11);
    assert!(s.selection.iter().all(|x| matches!(x, Sel::Edge { body, index, .. } if body == "B" && *index != 5)));
    // A body: the other shown bodies; a hidden one is left out.
    run(&mut s, "select.set", json!({"items":[{"type":"body","name":"A"}]}));
    run(&mut s, "select.invert", json!({}));
    assert_eq!(s.selection, [Sel::Body { name: "B".into() }, Sel::Body { name: "C".into() }]);
    s.visibility.hidden_bodies.push("C".into());
    run(&mut s, "select.set", json!({"items":[{"type":"body","name":"A"}]}));
    run(&mut s, "select.invert", json!({}));
    assert_eq!(s.selection, [Sel::Body { name: "B".into() }]);
    // A body with a face of it selected: the other faces of that body, not the other bodies.
    run(&mut s, "select.set", json!({"items":[{"type":"body","name":"A"},{"type":"face","body":"A","index":2},{"type":"feature","id":1}]}));
    run(&mut s, "select.invert", json!({}));
    assert_eq!(faces(&s, "A"), [0, 1, 3, 4, 5]);
    assert!(!s.selection.iter().any(|x| matches!(x, Sel::Body { .. })), "the body is where the faces invert");
    assert!(s.selection.contains(&Sel::Feature { id: 1 }), "a feature stays selected");
    // Another body beside it: A is still not taken back as a whole body.
    run(&mut s, "select.set", json!({"items":[{"type":"body","name":"A"},{"type":"face","body":"A","index":0},{"type":"body","name":"B"}]}));
    run(&mut s, "select.invert", json!({}));
    assert_eq!(faces(&s, "A"), [1, 2, 3, 4, 5]);
    assert!(!s.selection.iter().any(|x| matches!(x, Sel::Body { .. })), "neither A nor B (C is hidden)");
    // Nothing of those kinds: refused, the selection unchanged.
    run(&mut s, "select.set", json!({"items":[{"type":"feature","id":1}]}));
    let before = s.selection.clone();
    assert!(s.execute("select.invert", &json!({})).is_err());
    assert_eq!(s.selection, before);
    run(&mut s, "select.clear", json!({}));
    assert!(s.execute("select.invert", &json!({})).is_err());
    assert!(s.execute("select.invert", &json!({"kind":"face"})).is_err(), "no parameters");
    assert_eq!((s.undo.len(), s.redo.len()), history, "not an undo step");
}

/// Invert Selection leaves out bodies a hidden folder hides, and its 10,000 limit counts the
/// items it keeps; a refusal leaves the selection as it was.
#[test]
fn select_invert_skips_folder_hidden_bodies_and_counts_kept_items_in_its_limit() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "solid.box", json!({"corner":[x,0,0],"length":10,"width":10,"height":10,"body_name":name}));
    }
    run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/bodies"], "visible": false}));
    assert!(!s.body_visible("B"));
    run(&mut s, "select.set", json!({"items":[{"type":"body","name":"A"}]}));
    run(&mut s, "select.invert", json!({}));
    assert!(s.selection.is_empty(), "B is hidden by its folder: {:?}", s.selection);
    run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/bodies"], "visible": true}));

    // 9,999 kept features and one face of A: five faces more would be 10,004 items.
    run(&mut s, "select.set", json!({"items":[{"type":"face","body":"A","index":0}]}));
    s.selection.extend((1..10_000).map(|id| Sel::Feature { id }));
    let before = s.selection.clone();
    let err = s.execute("select.invert", &json!({})).unwrap_err().to_string();
    assert!(err.contains("too many items"), "{err}");
    assert_eq!(s.selection, before, "the selection stays as it was");
}

#[test]
fn select_same_look_uses_resolved_looks_without_document_history_edits_and_refuses_hostile_input() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20), ("C", 40)] {
        run(&mut s, "solid.box", json!({"corner":[x,0,0],"length":10,"width":10,"height":10,"body_name":name}));
    }
    run(&mut s, "appearance.assign", json!({"bodies":["A","B"],"appearance":"ABS - Red"}));
    run(&mut s, "appearance.assign", json!({"bodies":["C"],"appearance":"ABS - Blue"}));
    run(&mut s, "appearance.assign", json!({"body":"C","faces":[[40,5,5]],"appearance":"ABS - Red"}));
    let doc = s.doc.clone();
    let history = (s.undo.len(), s.redo.len(), s.evaluations);
    run(&mut s, "select.same_look", json!({"body":"A"}));
    assert_eq!(s.selection.len(), 3);
    let point = cad_values::Vec3::new(40.0, 5.0, 5.0);
    let face = solidcraft_doc::appearance::face_index_at(s.world_state().unwrap().body("C").unwrap(), point).unwrap();
    run(&mut s, "select.set", json!({"items":[Sel::Face {body:"C".into(),index:face,point}]}));
    run(&mut s, "select.same_look", json!({}));
    assert_eq!(s.selection.len(), 3);
    run(&mut s, "select.same_look", json!({"body":"C"}));
    assert_eq!(s.selection, [Sel::Body { name: "C".into() }]);
    let selected = s.selection.clone();
    // Session treats null parameters as the command's empty/default object.
    run(&mut s, "select.same_look", Value::Null);
    for params in [
        json!([]),
        json!({"body":"missing"}),
        json!({"body":"A","face":u64::MAX}),
        json!({"body":"A","face":-1}),
        json!({"body":1}),
        json!({"body":"A","extra":true}),
    ] {
        assert!(s.execute("select.same_look", &params).is_err(), "{params}");
        assert_eq!(s.selection, selected);
    }
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
    assert_eq!(history, (s.undo.len(), s.redo.len(), s.evaluations));
}

/// #18105: Select Sharp Edges takes the edges whose faces turn by more than the threshold,
/// judged on the exact faces. A 20 mm box with one edge rounded keeps its 11 other edges and gains
/// the round's two end arcs, all at 90°; the round's two tangent edges are never taken.
#[test]
fn select_sharp_edges_takes_creases_over_the_angle_and_never_a_rounds_tangent_edges() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":20,"width":20,"height":20,"body_name":"Block"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 10, 20]], "radius": 4}));
    assert_eq!(run(&mut s, "select.sharp_edges", json!({"angle_deg": 30}))["selected"], 13);
    for sel in &s.selection {
        let Sel::Edge { body, point, .. } = sel else { panic!("not an edge: {sel:?}") };
        assert_eq!(body, "Block");
        let tangent = |x: f64, z: f64| (point.x - x).abs() < 1e-6 && (point.z - z).abs() < 1e-6;
        assert!(!tangent(16.0, 20.0) && !tangent(20.0, 16.0), "a tangent edge is taken at {point:?}");
    }
    assert_eq!(run(&mut s, "select.sharp_edges", json!({"angle_deg": 89, "body": "Block"}))["selected"], 13);
    assert_eq!(run(&mut s, "select.sharp_edges", json!({"angle_deg": 91}))["selected"], 0);
    // With no angle (command search, a key, the menu) it takes 30°.
    assert_eq!(run(&mut s, "select.sharp_edges", json!({}))["selected"], 13);
    assert_eq!(run(&mut s, "select.sharp_edges", Value::Null)["selected"], 13);
    // An edge already picked, at another point than the analysis's, is not added twice.
    let Some(Sel::Edge { body, index, .. }) = s.selection.first().cloned() else { panic!("no edge: {:?}", s.selection) };
    s.selection = vec![Sel::Edge { body, index, point: Default::default() }];
    assert_eq!(run(&mut s, "select.sharp_edges", json!({"add": true}))["selected"], 13);
    run(&mut s, "select.set", json!({"items":[{"type":"body","name":"Block"}]}));
    assert_eq!(run(&mut s, "select.sharp_edges", json!({"angle_deg": 45, "add": true}))["selected"], 14);
    // A surface body (an open tube with square corners) is not searched, and refused by name.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 0], "p1": [50, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Square", "distance": "10 mm", "name": "Tube", "body_name": "Tube"}));
    assert_eq!(run(&mut s, "select.sharp_edges", json!({}))["selected"], 13);
    assert!(s.execute("select.sharp_edges", &json!({"body": "Tube"})).is_err());
    run(&mut s, "select.set", json!({"items":[{"type":"body","name":"Block"}]}));
    assert_eq!(run(&mut s, "select.sharp_edges", json!({"angle_deg": 45, "add": true}))["selected"], 14);
    let history = (s.undo.len(), s.redo.len());
    let selected = s.selection.clone();
    for params in [
        json!({"angle_deg": 0}),
        json!({"angle_deg": 180}),
        json!({"angle_deg": "30"}),
        json!({"angle_deg": 30, "body": "missing"}),
        json!({"angle_deg": 30, "extra": 1}),
        json!([]),
    ] {
        assert!(s.execute("select.sharp_edges", &params).is_err(), "{params}");
        assert_eq!(s.selection, selected);
    }
    assert_eq!(history, (s.undo.len(), s.redo.len()));
}

/// `convexity` picks the outward corners (the edges to break) or the inward ones: a 40 x 20 x 10
/// slab with a 20 x 20 x 10 step on it is an L-shaped prism with 18 edges at 90°, 17 turning
/// outward and the one where the step meets the slab turning inward. Without it all 18 are taken,
/// as before; a refused value leaves the selection as it was.
#[test]
fn select_sharp_edges_takes_the_outward_corners_or_the_inward_ones() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":40,"width":20,"height":10,"body_name":"Block"}));
    run(&mut s, "solid.box", json!({"corner":[0,0,10],"length":20,"width":20,"height":10,"operation":"join","targets":["Block"]}));
    assert_eq!(run(&mut s, "select.sharp_edges", json!({}))["selected"], 18);
    assert_eq!(run(&mut s, "select.sharp_edges", json!({"convexity": "any"}))["selected"], 18);
    assert_eq!(run(&mut s, "select.sharp_edges", json!({"convexity": "convex"}))["selected"], 17);
    for sel in &s.selection {
        let Sel::Edge { point, .. } = sel else { panic!("not an edge: {sel:?}") };
        // The inward edge runs along y where the step (x up to 20) meets the slab's top (z = 10).
        assert!(!((point.x - 20.0).abs() < 1e-6 && (point.z - 10.0).abs() < 1e-6), "the inward edge is taken: {point:?}");
    }
    assert!(run(&mut s, "select.sharp_edges", json!({"convexity": "convex"})).get("unclassified").is_none(), "every edge is between two faces");
    assert_eq!(run(&mut s, "select.sharp_edges", json!({"convexity": "concave"}))["selected"], 1);
    let Some(Sel::Edge { point, .. }) = s.selection.first().cloned() else { panic!("no edge: {:?}", s.selection) };
    assert!((point.x - 20.0).abs() < 1e-6 && (point.z - 10.0).abs() < 1e-6, "{point:?}");
    // Every edge turns 90°: above that angle none is taken, either way.
    assert_eq!(run(&mut s, "select.sharp_edges", json!({"convexity": "convex", "angle_deg": 91}))["selected"], 0);
    let selected = s.selection.clone();
    for params in [json!({"convexity": "round"}), json!({"convexity": 1})] {
        assert!(s.execute("select.sharp_edges", &params).is_err(), "{params}");
        assert_eq!(s.selection, selected);
    }
}

/// The same on curved edges: a 20 mm round slug with a bore and a boss on top. The rims of the bore
/// and the top of the boss turn outward; the circle where the boss meets the slug turns inward.
#[test]
fn select_sharp_edges_tells_the_rim_of_a_bore_from_the_foot_of_a_boss() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 10, "base": [0, 0, 0], "axis": "Z", "body_name": "Slug"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 10, "base": [5, 0, 0], "axis": "Z", "operation": "cut", "targets": ["Slug"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 5, "base": [-4, 0, 10], "axis": "Z", "operation": "join", "targets": ["Slug"]}));
    let picked = |s: &Session| -> Vec<(f64, f64, f64)> {
        s.selection
            .iter()
            .map(|sel| {
                let Sel::Edge { point, .. } = sel else { panic!("not an edge: {sel:?}") };
                (point.x, point.y, point.z)
            })
            .collect()
    };
    // Where an edge's point lies: about the bore's axis, or about the boss's, at which height.
    let on = |p: &(f64, f64, f64), cx: f64, r: f64, z: f64| ((p.0 - cx).det_hypot(p.1) - r).abs() < 1e-6 && (p.2 - z).abs() < 1e-6;
    let all = run(&mut s, "select.sharp_edges", json!({}))["selected"].as_u64().unwrap();
    let convex = run(&mut s, "select.sharp_edges", json!({"convexity": "convex"}))["selected"].as_u64().unwrap();
    let outward = picked(&s);
    assert!(outward.iter().any(|p| on(p, 5.0, 2.0, 10.0)), "the bore's top rim: {outward:?}");
    assert!(outward.iter().any(|p| on(p, 5.0, 2.0, 0.0)), "the bore's bottom rim: {outward:?}");
    assert!(outward.iter().any(|p| on(p, -4.0, 3.0, 15.0)), "the boss's top rim: {outward:?}");
    assert!(!outward.iter().any(|p| on(p, -4.0, 3.0, 10.0)), "the boss's foot is inward: {outward:?}");
    let reply = run(&mut s, "select.sharp_edges", json!({"convexity": "concave"}));
    let inward = picked(&s);
    assert!(!inward.is_empty() && inward.iter().all(|p| on(p, -4.0, 3.0, 10.0)), "only the boss's foot: {inward:?}");
    assert!(reply.get("unclassified").is_none(), "{reply}");
    assert_eq!(convex + reply["selected"].as_u64().unwrap(), all, "every sharp edge is one or the other");
}

/// When the kernel cannot classify a sharp edge's side (returning `None` or failing/panicking),
/// both `convex` and `concave` leave the edge out of the selection and list it as `unclassified`.
#[cfg(feature = "solidcore")]
#[test]
fn select_sharp_edges_lists_unreadable_edges_as_unclassified() {
    use solidcraft_kernel::api::query::{AxialExtent, OutlineStretch, QueryRefused};
    use solidcraft_kernel::api::record::brep::Brep;
    use solidcraft_kernel::api::{BackendError, BackendId, Exported, HeldBody, HeldQueries, HeldTopology};

    #[derive(Debug)]
    struct UnreadableSides(Brep);
    struct UnreadableQueries;

    impl HeldBody for UnreadableSides {
        fn backend(&self) -> BackendId {
            BackendId("unreadable-sides")
        }
        fn export(&self) -> Result<Exported, BackendError> {
            Ok(Exported { record: self.0.clone(), history: None })
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
            Some(Ok(solidcraft_kernel::api::topology::of_record(&self.0)))
        }
        fn queries(&self) -> Option<Result<Box<dyn HeldQueries + '_>, BackendError>> {
            Some(Ok(Box::new(UnreadableQueries)))
        }
    }

    impl HeldQueries for UnreadableQueries {
        fn edge_at(&self, _: u64, _: f64) -> Option<([f64; 3], [f64; 3])> {
            None
        }
        fn edge_interval(&self, _: u64) -> Option<[f64; 2]> {
            None
        }
        fn edge_faces(&self, _: u64) -> Vec<u64> {
            Vec::new()
        }
        fn edge_is_line(&self, _: u64) -> bool {
            false
        }
        fn edge_points(&self, _: u64, _: f64) -> Option<Vec<(f64, [f64; 3])>> {
            None
        }
        fn outline_stretches(&self, _: [f64; 3], _: f64) -> Result<Vec<OutlineStretch>, QueryRefused> {
            Ok(Vec::new())
        }
        fn edge_distance(&self, _: u64, _: [f64; 3], _: f64) -> Option<f64> {
            None
        }
        fn face_uv(&self, _: u64, _: [f64; 3], _: f64) -> Option<[f64; 2]> {
            None
        }
        fn face_normal(&self, _: u64, _: [f64; 2]) -> Option<[f64; 3]> {
            None
        }
        fn face_point(&self, _: u64, _: [f64; 2]) -> Option<[f64; 3]> {
            None
        }
        fn face_contains(&self, _: u64, _: [f64; 3], _: f64) -> bool {
            false
        }
        fn faces_at(&self, _: [f64; 3], _: f64) -> Vec<(f64, u64)> {
            Vec::new()
        }
        fn faces_against(&self, _: [f64; 3], _: &[([f64; 3], [f64; 3])], _: f64) -> Vec<u64> {
            Vec::new()
        }
        fn ray(&self, _: [f64; 3], _: [f64; 3], _: f64, _: f64) -> Result<Vec<(f64, u64, [f64; 3])>, u64> {
            Ok(Vec::new())
        }
        fn ray_known(&self, _: [f64; 3], _: [f64; 3], _: f64, _: f64) -> (Vec<(f64, u64, [f64; 3])>, Option<u64>) {
            (Vec::new(), None)
        }
        fn cylinder_angle_in_v(&self, _: u64) -> Option<bool> {
            None
        }
        fn cylinder_axial_extent(&self, _: u64, _: f64) -> Option<AxialExtent> {
            None
        }
        fn closest_in_ball_known(&self, _: [f64; 3], _: f64, _: f64) -> (Option<(f64, u64, [f64; 3])>, Vec<u64>) {
            (None, Vec::new())
        }
        fn sharp_edge_side(&self, edge: u64, _: f64, _: f64) -> Option<bool> {
            if edge.is_multiple_of(2) {
                panic!("cannot read sharp edge side");
            }
            None
        }
        fn sharp_convex_edges(&self, _: f64, _: f64) -> Vec<(u64, [f64; 2])> {
            Vec::new()
        }
        fn point_near_edges(&self, _: &[(u64, [f64; 2])], _: [f64; 3], _: f64) -> bool {
            false
        }
    }

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":10,"width":10,"height":10,"body_name":"Block"}));
    let rec = s.world_state().unwrap().body("Block").unwrap().body.record().clone();
    let held = solidcraft_kernel::Body::held(std::sync::Arc::new(UnreadableSides(rec)));
    let last = s.model.results.last_mut().expect("box feature result");
    let mut next = (*last.state).clone();
    next.bodies.push(solidcraft_doc::ModelBody::new("Unreadable".into(), held, last.id));
    last.state = std::sync::Arc::new(next);

    assert_eq!(run(&mut s, "select.sharp_edges", json!({"body": "Unreadable"}))["selected"], 12);
    for convexity in ["convex", "concave"] {
        let reply = run(&mut s, "select.sharp_edges", json!({"body": "Unreadable", "convexity": convexity}));
        assert_eq!(reply["selected"], 0, "{convexity}: {reply}");
        assert!(s.selection.is_empty(), "{convexity}: {:?}", s.selection);
        let unclassified = reply["unclassified"].as_array().unwrap_or_else(|| panic!("{convexity}: {reply}"));
        let mut edges: Vec<usize> = unclassified
            .iter()
            .map(|entry| {
                assert_eq!(entry["body"], "Unreadable", "{convexity}: {entry}");
                entry["edge"].as_u64().unwrap() as usize
            })
            .collect();
        edges.sort_unstable();
        assert_eq!(edges, (0..12).collect::<Vec<_>>(), "{convexity}: {reply}");
    }
}

/// #18096: Select Parallel Edges takes the straight edges parallel to one, by their exact lines:
/// the four edges of a box that run along the picked one (two of them shortened by the round). With no parameters (command search, a
/// key, the menu) it takes the selected edge. A curved edge is refused.
#[test]
fn select_parallel_edges_takes_a_box_edges_four_parallels_and_refuses_a_curved_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":20,"width":10,"height":5,"body_name":"Block"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 5, 5]], "radius": 1}));
    let history = (s.undo.len(), s.redo.len());
    run(&mut s, "select.set", json!({"items":[{"type":"edge","body":"Block","point":[10,0,0]}]}));
    assert_eq!(run(&mut s, "select.parallel_edges", json!({}))["selected"], 4);
    for sel in &s.selection {
        let Sel::Edge { body, point, .. } = sel else { panic!("not an edge: {sel:?}") };
        assert_eq!(body, "Block");
        assert!([0.0, 10.0].contains(&point.y) && [0.0, 5.0].contains(&point.z), "not one of the box's edges along x: {point:?}");
    }
    // Along y: the box's four, less the rounded one, plus the round's two tangent lines.
    run(&mut s, "select.set", json!({"items":[{"type":"edge","body":"Block","point":[20,5,0]}]}));
    assert_eq!(run(&mut s, "select.parallel_edges", Value::Null)["selected"], 5);
    let Some(Sel::Edge { index, .. }) = s.selection.first().cloned() else { panic!("no edge selected") };
    assert_eq!(run(&mut s, "select.parallel_edges", json!({"body":"Block","edge":index}))["selected"], 5);
    // An arc at the end of the round: its middle is 45 degrees round the axis at (1, y, 4).
    let half = std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "select.set", json!({"items":[{"type":"edge","body":"Block","point":[1.0 - half, 0, 4.0 + half]}]}));
    let Some(Sel::Edge { index: arc, .. }) = s.selection.first().cloned() else { panic!("no arc selected") };
    run(&mut s, "select.set", json!({"items":[{"type":"face","body":"Block","point":[10,5,5]}]}));
    let selected = s.selection.clone();
    for params in [
        json!({}),
        json!({"body":"Block","edge":arc}),
        json!({"body":"Block","edge":100_000}),
        json!({"body":"missing","edge":0}),
        json!({"edge":0}),
        json!({"body":"Block","edge":-1}),
        json!({"body":"Block","edge":0,"extra":1}),
        json!([]),
    ] {
        assert!(s.execute("select.parallel_edges", &params).is_err(), "{params}");
        assert_eq!(s.selection, selected);
    }
    assert_eq!(history, (s.undo.len(), s.redo.len()));
}

/// A plate with two holes of different radii, a rounded corner, a chamfered rim, a filleted rim and
/// a dent of a ball: every kind of surface but a freeform one.
fn plate_of_many_surfaces(s: &mut Session) {
    run(s, "solid.box", json!({"corner":[0,0,0],"length":60,"width":40,"height":10,"body_name":"Plate"}));
    run(s, "solid.cylinder", json!({"base":[15,20,0],"radius":4,"height":10,"operation":"cut"}));
    run(s, "solid.cylinder", json!({"base":[45,20,0],"radius":6,"height":10,"operation":"cut"}));
    run(s, "solid.sphere", json!({"center":[30,8,10],"radius":3,"operation":"cut"}));
    run(s, "solid.fillet", json!({"edges":[[0,0,5]],"radius":5}));
    run(s, "solid.chamfer", json!({"edges":[[19,20,10]],"distance":1}));
    run(s, "solid.fillet", json!({"edges":[[51,20,10]],"radius":1}));
}

/// #18104: Select Same Surface Type takes every face of a body on the picked face's kind of surface,
/// whatever its radius, and each selected face adds its own kind. A kind can be named instead.
#[test]
fn select_same_surface_takes_every_face_on_that_kind_of_surface() {
    let mut s = Session::default();
    plate_of_many_surfaces(&mut s);
    run(&mut s, "solid.cylinder", json!({"base":[100,0,0],"radius":5,"height":10,"operation":"new","body_name":"Rod"}));
    // An oval post: its side is no cylinder.
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.ellipse", json!({"center":[150,0],"major":[160,0],"minor_radius":5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":10,"operation":"new","body_name":"Oval"}));
    let history = (s.undo.len(), s.redo.len());
    let face = |point: [f64; 3]| json!({"type":"face","body":"Plate","point":point});
    let hole = face([11.0, 20.0, 4.0]);
    run(&mut s, "select.set", json!({"items":[hole.clone()]}));
    // Both holes and the rounded corner, not the rod's side.
    assert_eq!(run(&mut s, "select.same_surface", json!({}))["selected"], 3);
    assert!(s.selection.iter().all(|sel| matches!(sel, Sel::Face { body, .. } if body == "Plate")), "{:?}", s.selection);
    assert_eq!(run(&mut s, "select.same_surface", Value::Null)["selected"], 3, "again from what it selected");
    let Some(Sel::Face { index, .. }) = s.selection.first().cloned() else { panic!("no face selected") };
    // A hole and the top: the three round faces and the six flat ones.
    run(&mut s, "select.set", json!({"items":[hole, face([30.0, 30.0, 10.0])]}));
    assert_eq!(run(&mut s, "select.same_surface", json!({}))["selected"], 9);
    assert_eq!(run(&mut s, "select.same_surface", json!({"body":"Plate","face":index}))["selected"], 3);
    for (kind, count) in [("plane", 6), ("cylinder", 3), ("cone", 1), ("sphere", 1), ("torus", 1), ("freeform", 0)] {
        assert_eq!(run(&mut s, "select.same_surface", json!({"body":"Plate","kind":kind}))["selected"], count, "{kind}");
    }
    assert_eq!(run(&mut s, "select.same_surface", json!({"body":"Oval","kind":"freeform"}))["selected"], 1);
    // A kind with no body named: the selected bodies, or the bodies of the selected faces.
    run(&mut s, "select.set", json!({"items":[{"type":"body","name":"Plate"},{"type":"body","name":"Rod"}]}));
    assert_eq!(run(&mut s, "select.same_surface", json!({"kind":"cylinder"}))["selected"], 4);
    assert_eq!(run(&mut s, "select.same_surface", json!({"kind":"plane"}))["selected"], 8);
    assert_eq!(history, (s.undo.len(), s.redo.len()), "a selection is no undo step");
}

/// What Select Same Surface Type refuses leaves the selection as it was.
#[test]
fn select_same_surface_refuses_what_it_cannot_judge() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":20,"width":10,"height":5,"body_name":"Block"}));
    let path = std::env::temp_dir().join(format!("solidcraft-same-surface-{}.stl", std::process::id()));
    run(&mut s, "file.export_stl", json!({"path": path.to_string_lossy()}));
    run(&mut s, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
    std::fs::remove_file(&path).unwrap();
    let net = s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).expect("a mesh body");
    run(&mut s, "select.set", json!({"items":[{"type":"body","name":"Block"}]}));
    let selected = s.selection.clone();
    for params in [
        json!({}),
        json!({"body":"Block"}),
        json!({"face":0}),
        json!({"body":"Block","face":6}),
        json!({"body":"Block","face":-1}),
        json!({"body":"Block","face":0,"kind":"plane"}),
        json!({"body":"Block","kind":"flat"}),
        json!({"body":"missing","kind":"plane"}),
        json!({"body":net,"kind":"plane"}),
        json!({"body":net,"face":0}),
        json!({"body":"Block","kind":"plane","extra":1}),
        json!([]),
    ] {
        assert!(s.execute("select.same_surface", &params).is_err(), "{params}");
        assert_eq!(s.selection, selected, "{params}");
    }
}

/// A body changed by a few hundred features in a row whose names nothing asks for, then
/// filleted: reordering or moving an earlier feature evaluates them all again, and the fillet
/// finds its edge by the names of the body before it, which are worked out from the body before
/// that, and so on back to the start. That walk recursed once per feature and overflowed the
/// window thread's stack (1 MB on Windows), ending the app (#7587, #7926). On a thread with that
/// stack, both moves are made.
#[test]
fn a_move_before_a_long_history_of_one_body_fits_a_window_threads_stack() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Peg"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "body_name": "Other"}));
    for i in 0..300 {
        run(&mut s, "solid.move", json!({"bodies": ["Peg"], "translate": [0, 0, if i % 2 == 0 { 1 } else { -1 }]}));
    }
    run(&mut s, "solid.fillet", json!({"body": "Peg", "radius": 1, "edges": [[5, 0, 10]]}));
    let other = s.doc.features.get(1).map(|f| f.id).unwrap();
    let fillet = s.doc.features.last().map(|f| f.id).unwrap();
    let moved = std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(move || {
            run(&mut s, "timeline.reorder", json!({"feature": other, "position": 0}));
            assert!(s.model.result(fillet).is_some_and(|r| r.error.is_none()), "the fillet is made after the reorder");
            run(&mut s, "timeline.move_many", json!({"features": [other], "position": 2}));
            assert_eq!(s.doc.features.get(1).map(|f| f.id), Some(other));
            assert!(s.model.result(fillet).is_some_and(|r| r.error.is_none()), "the fillet is made after the move");
        })
        .unwrap()
        .join();
    assert!(moved.is_ok());
}

/// A fillet on the curved top edge of an extruded spline profile certifies its blend with
/// series whose coefficient tables, held inline, filled a window thread's 1 MB stack before the
/// kernel finished (#16147, #16489). On a thread with that stack, the design is built and the
/// fillet's result is its own, not an aborted process.
#[test]
fn a_fillet_on_a_spline_edge_fits_a_window_threads_stack() {
    let built = std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(|| {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "profile"}));
            run(&mut s, "sketch.spline.fit_point", json!({"points": [[10, 10], [15, 14], [20, 15.5], [25, 14], [30, 10]]}));
            run(&mut s, "sketch.line", json!({"points": [[30, 10], [10, 10]]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "profile", "distance": 20, "operation": "new", "name": "boss", "body_name": "boss"}));
            run(
                &mut s,
                "solid.fillet",
                json!({"body": "boss", "edges": [[20.0, 15.5, 20.0]], "radius": 1, "tangent_chain": false, "name": "top_fillet"}),
            );
            let fillet = s.doc.features.last().map(|f| f.id).unwrap();
            assert!(s.model.result(fillet).is_some());
        })
        .unwrap()
        .join();
    assert!(built.is_ok());
}

/// Deleting a timeline folder takes the joints in it, so it takes their motion study keys and
/// hidden marks too (as Delete Joint does). A hidden mark left on the deleted joint's number is
/// saved with the design and would hide a joint made later that is given the same number.
#[test]
fn deleting_a_folder_takes_its_joints_study_keys_and_hidden_marks() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Part"}));
    let joint = run(&mut s, "joint.as_built", json!({"type":"revolute", "a":0, "b":"Part", "name":"Hinge"}))["joint"].as_u64().unwrap();
    run(&mut s, "motion.study", json!({"name":"Swing", "steps":10, "keys":[{"joint":"Hinge", "points":[[0, 0], [10, 90]]}]}));
    run(&mut s, "browser.visibility", json!({"joints":["Hinge"], "visible":false}));
    let folder = new_folder(&mut s, json!({"name":"Mech", "joints":["Hinge"]}));
    assert!(s.visibility.hidden_joints.contains(&joint));
    run(&mut s, "timeline.delete", json!({"groups":[folder]}));
    assert!(s.doc.assembly.joints.is_empty(), "the folder's joint is deleted");
    let keys = run(&mut s, "motion.list", json!({}))["studies"][0]["keys"].clone();
    assert_eq!(keys, json!([]), "the study still keys the deleted joint");
    assert!(!s.visibility.hidden_joints.contains(&joint), "the deleted joint is still marked hidden");
    // One undo brings the joint back with its key and its hidden mark.
    run(&mut s, "edit.undo", json!({}));
    let keys = run(&mut s, "motion.list", json!({}))["studies"][0]["keys"].clone();
    assert_eq!(keys[0]["joint_name"], "Hinge", "{keys}");
    assert!(s.visibility.hidden_joints.contains(&joint), "undo keeps the hidden mark");
}

#[test]
fn timeline_joint_folders_are_mixed_saved_and_undoable() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Profile"}));
    run(&mut s, "component.create", json!({"name":"Part"}));
    let joint = run(&mut s, "joint.as_built", json!({"type":"revolute", "a":0, "b":"Part", "name":"Hinge"}))["joint"].as_u64().unwrap();
    let folder = run(&mut s, "timeline.group", json!({"name":"Mixed", "features":["Profile"], "joints":["Hinge", joint]}))["group"].as_u64().unwrap();
    assert_eq!(s.doc.timeline_groups[0].joints, [joint]);
    assert_eq!(s.doc.timeline_groups[0].features.len(), 1);
    assert_eq!(run(&mut s, "timeline.inspect", json!({"group":folder}))["joints"], json!([joint]));
    let saved = s.doc.to_json();
    let reopened = solidcraft_doc::Document::from_json(&saved).unwrap();
    assert_eq!(reopened.to_json(), saved);
    // A folder naming a joint the design doesn't have, or one twice, opens without that entry
    // (#9373).
    let mut damaged: Value = serde_json::from_str(&saved).unwrap();
    damaged["timeline_groups"][0]["joints"] = json!([u64::MAX]);
    assert!(solidcraft_doc::Document::from_json(&damaged.to_string()).unwrap().timeline_groups[0].joints.is_empty());
    damaged["timeline_groups"][0]["joints"] = json!([joint, joint]);
    assert_eq!(solidcraft_doc::Document::from_json(&damaged.to_string()).unwrap().timeline_groups[0].joints, [joint]);
    let destination = run(&mut s, "timeline.group", json!({"name":"Destination"}))["group"].as_u64().unwrap();
    run(&mut s, "timeline.move_to_group", json!({"joints":[joint], "group":destination}));
    assert!(s.doc.timeline_groups[0].joints.is_empty());
    assert_eq!(s.doc.timeline_groups[1].joints, [joint]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.timeline_groups[0].joints, [joint]);
    // Both contents of a nested folder participate in the same toggle and undo.
    run(&mut s, "timeline.move_to_group", json!({"groups":[folder], "group":destination}));
    let before = s.doc.clone();
    run(&mut s, "timeline.suppress", json!({"groups":[destination]}));
    assert!(s.doc.features[0].suppressed && s.doc.assembly.joints[0].suppressed);
    run(&mut s, "timeline.suppress", json!({"groups":[destination]}));
    assert!(!s.doc.features[0].suppressed && !s.doc.assembly.joints[0].suppressed);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.features[0].suppressed && s.doc.assembly.joints[0].suppressed);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(*s.doc, *before);
    run(&mut s, "timeline.delete", json!({"groups":[destination]}));
    assert!(s.doc.features.is_empty() && s.doc.assembly.joints.is_empty() && s.doc.timeline_groups.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(*s.doc, *before);
    run(&mut s, "timeline.ungroup", json!({"group":folder}));
    assert_eq!(s.doc.timeline_groups[0].joints, [joint], "contents promote to the surviving parent");
    run(&mut s, "timeline.ungroup", json!({"group":destination}));
    assert!(s.doc.timeline_groups.is_empty());
    assert_eq!(s.doc.assembly.joints[0].id, joint);
    let folder = run(&mut s, "timeline.group", json!({"joints":vec![joint; 10_000]}))["group"].as_u64().unwrap();
    assert_eq!(s.doc.timeline_groups[0].joints, [joint], "the 10000-entry cap is inclusive and deduplicated");
    run(&mut s, "timeline.move_to_group", json!({"joints":["Hinge"], "group":null}));
    assert!(s.doc.timeline_groups[0].joints.is_empty());
    run(&mut s, "timeline.move_to_group", json!({"joints":["Hinge"], "group":folder}));
    run(&mut s, "timeline.suppress", json!({"groups":[folder]}));
    assert!(s.doc.assembly.joints[0].suppressed, "joint-only folders suppress too");
    run(&mut s, "joint.delete", json!({"joint":joint}));
    assert!(s.doc.timeline_groups[0].joints.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.timeline_groups[0].joints, [joint]);
    run(&mut s, "component.delete", json!({"component":"Part"}));
    assert!(s.doc.assembly.joints.is_empty());
    assert!(s.doc.timeline_groups.is_empty(), "the joint-only folder the delete emptied goes with it (#24529)");
    assert!(solidcraft_doc::Document::from_json(&s.doc.to_json()).is_ok());
}

#[test]
fn timeline_joint_folders_reject_hostile_joint_references_atomically() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Part"}));
    let joint = run(&mut s, "joint.as_built", json!({"type":"rigid", "a":0, "b":"Part"}))["joint"].as_u64().unwrap();
    let folder = run(&mut s, "timeline.group", json!({}))["group"].as_u64().unwrap();
    for command in ["timeline.group", "timeline.move_to_group"] {
        for joints in
            [json!([u64::MAX]), json!([-1]), json!([1e100]), json!(["missing"]), json!([{}]), json!([null]), json!("bad"), json!(vec![joint; 10_001])]
        {
            let before = s.doc.to_json();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.execute(command, &json!({"joints":joints, "group":folder}))));
            let error = result.unwrap().unwrap_err();
            assert!(
                matches!(&error, crate::EngineError::BadParams { .. }),
                "{command} must reject invalid joint references without an internal panic: {error}"
            );
            assert_eq!(s.doc.to_json(), before);
        }
    }
}

/// A reference image is shared, not copied, by every edit after it: each undo state holds the
/// design as it was, and a copied image of up to 16 MiB per state would hold gigabytes.
#[test]
fn edits_after_a_canvas_share_its_image_with_every_undo_state() {
    let mut s = Session::default();
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend([0, 0, 0, 4, 0, 0, 0, 2, 8, 6, 0, 0, 0, 0, 0, 0, 0]);
    png.resize(64 << 10, 0);
    run(&mut s, "canvas.insert", json!({"path": crate::tests::image_file(&png), "plane": "XY", "width": 40}));
    for i in 0..20 {
        run(&mut s, "parameters.add", json!({"name": format!("p{i}"), "expression": "10 mm"}));
    }
    let image = s.doc.canvases[0].data.as_ptr();
    let copies = s.undo.iter().filter_map(|u| u.doc.canvases.first()).filter(|c| c.data.as_ptr() != image).count();
    assert_eq!(copies, 0, "undo states holding their own copy of the image");
    for _ in 0..20 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.doc.canvases[0].data.as_ptr(), image, "undo brings back the same image");
    assert_eq!(s.doc.canvases[0].bytes(), png.as_slice());
}

#[test]
fn app_bar_reset_is_registered_and_only_requests_a_ui_reset() {
    let mut s = Session::default();
    let before = (s.doc.to_json(), s.revision, s.undo.len(), s.redo.len());
    let spec = crate::find_command("ui.appBarReset").unwrap();
    assert_eq!(spec.label, "Reset App Bar");
    assert_eq!(spec.part, crate::cmd::Part::Any);
    assert!((spec.enabled)(&s).is_ok());
    assert!(!spec.undoable && !spec.reads_model);
    assert_eq!(spec.tab, "", "palette command, without a ribbon placement");
    assert_eq!(s.execute(spec.id, &json!({})).unwrap(), json!({"reset":true}));
    assert_eq!((s.doc.to_json(), s.revision, s.undo.len(), s.redo.len()), before);
}

#[test]
fn app_bar_customize_validates_without_opening_or_changing_a_design() {
    let mut s = Session::default();
    let before = (s.doc.to_json(), s.revision, s.undo.len(), s.redo.len());
    let spec = crate::find_command("ui.appBarCustomize").unwrap();
    assert!(spec.info(&s).enabled);
    assert!(!spec.undoable);
    assert_eq!(s.execute(spec.id, &json!({})).unwrap(), json!({"available":true}));
    assert_eq!((s.doc.to_json(), s.revision, s.undo.len(), s.redo.len()), before);
}

#[test]
fn assistant_toggle_is_refused_headlessly_without_changing_the_document() {
    let mut s = Session::default();
    let before = (s.doc.to_json(), s.undo.len());
    let error = s.execute("ui.assistant", &json!({})).unwrap_err().to_string();
    assert!(error.contains("headless session"), "{error}");
    assert_eq!((s.doc.to_json(), s.undo.len()), before);
    let spec = crate::find_command("ui.assistant").unwrap();
    assert_eq!((spec.shortcut, spec.tab, spec.undoable), (Some("Ctrl+Shift+A"), "", false));
    // Command search likewise (#12190): S is its default key, not a reserved one.
    let error = s.execute("ui.palette", &json!({})).unwrap_err().to_string();
    assert!(error.contains("headless session"), "{error}");
    assert_eq!((s.doc.to_json(), s.undo.len()), before);
    let spec = crate::find_command("ui.palette").unwrap();
    assert_eq!((spec.shortcut, spec.tab, spec.undoable), (Some("S"), "", false));
    // Show/Hide likewise (#13241): V is its default key, and a script names what to hide.
    let error = s.execute("ui.toggle_visibility", &json!({})).unwrap_err().to_string();
    assert!(error.contains("headless session"), "{error}");
    assert_eq!((s.doc.to_json(), s.undo.len()), before);
    let spec = crate::find_command("ui.toggle_visibility").unwrap();
    assert_eq!((spec.shortcut, spec.tab, spec.undoable), (Some("V"), "", false));
    // Dialog OK likewise (#17416): it has no default key; the user binds one.
    let error = s.execute("ui.dialog_ok", &json!({})).unwrap_err().to_string();
    assert!(error.contains("headless session"), "{error}");
    assert_eq!((s.doc.to_json(), s.undo.len()), before);
    let spec = crate::find_command("ui.dialog_ok").unwrap();
    assert_eq!((spec.shortcut, spec.tab, spec.undoable), (None, "", false));
    // Dialog Apply likewise (#24180).
    let error = s.execute("ui.dialog_apply", &json!({})).unwrap_err().to_string();
    assert!(error.contains("headless session"), "{error}");
    assert_eq!((s.doc.to_json(), s.undo.len()), before);
    let spec = crate::find_command("ui.dialog_apply").unwrap();
    assert_eq!((spec.shortcut, spec.tab, spec.undoable), (None, "", false));
}

#[test]
fn reorder_reports_where_the_feature_is_or_why_it_did_not_move() {
    // #12140: a reorder never reports success while the feature stays put without saying so.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "operation": "new_body", "name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 10], [0, 10]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new_body", "name": "Pad"}));
    let names = |s: &Session| s.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
    // A position past the end, where the feature already is: nothing moved, and the note says why.
    let out = run(&mut s, "timeline.reorder", json!({"feature": "Pad", "position": 9}));
    assert_eq!((out["position"].as_u64(), out["from"].as_u64(), out["moved"].as_bool()), (Some(2), Some(2), Some(false)));
    assert!(out["note"].as_str().is_some_and(|n| n.contains("nothing moved") && n.contains("past the end")), "{out}");
    // Ahead of its own sketch: refused, naming the cause.
    let e = s.execute("timeline.reorder", &json!({"feature": "Pad", "position": 0})).unwrap_err().to_string();
    assert!(e.contains("breaks Pad") && e.contains("move that feature earlier first"), "{e}");
    assert_eq!(names(&s), ["Block", "Profile", "Pad"], "a refused move leaves the order");
    // Moving the sketch first lets the extrude follow; the reply gives the real index.
    let out = run(&mut s, "timeline.reorder", json!({"feature": "Profile", "position": 0}));
    assert_eq!((out["position"].as_u64(), out["from"].as_u64(), out["moved"].as_bool()), (Some(0), Some(1), Some(true)));
    let out = run(&mut s, "timeline.reorder", json!({"feature": "Pad", "position": 1}));
    assert_eq!((out["position"].as_u64(), out["moved"].as_bool()), (Some(1), Some(true)));
    assert!(out.get("note").is_none(), "{out}");
    assert_eq!(names(&s), ["Profile", "Pad", "Block"]);
    // `active` on a feature left in place: the note says only the marker moved.
    run(&mut s, "timeline.reorder", json!({"feature": "Block", "position": 2, "active": false}));
    let out = run(&mut s, "timeline.reorder", json!({"feature": "Block", "position": 2, "active": true}));
    assert_eq!((out["moved"].as_bool(), s.doc.marker), (Some(false), None));
    assert!(out["note"].as_str().is_some_and(|n| n.contains("only the history marker moved")), "{out}");
}

#[test]
fn reorder_refusal_after_a_feature_that_removes_its_body_does_not_blame_the_order_of_its_inputs() {
    // A fillet moved behind a cut that removes its whole body fails though what it uses is earlier.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Base"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 5, 10]], "radius": 1, "name": "Round"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 30, "corner": [-10, -10, -10], "operation": "cut", "name": "Clear"}));
    let e = s.execute("timeline.reorder", &json!({"feature": "Round", "position": 2})).unwrap_err().to_string();
    assert!(e.contains("breaks Round") && e.contains("changes what it works on") && !e.contains("earlier first"), "{e}");
}

/// #9622: a pattern or mirror moved above the feature it copies, or that feature moved below it,
/// is refused, naming both, though the evaluation alone found nothing broken (a pattern replays
/// its seed wherever the seed stands, so it still copied a boss that came after it). The check
/// reads the references every feature holds, so it is the same for each kind that names another.
#[test]
fn reorder_refuses_to_put_a_copy_ahead_of_the_feature_it_copies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "center": [0, 0, 5], "name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 5, "base": [-10, 0, 10], "operation": "join", "name": "Boss"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Boss"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10, "name": "Pat"}));
    run(&mut s, "solid.mirror", json!({"features": ["Boss"], "plane": "YZ", "name": "Mir"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "operation": "new_body", "name": "Block"}));
    let names = |s: &Session| s.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
    let volume = |s: &Session| s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum::<f64>();
    // The box, three bosses (π·3²·5 each: the seed, its pattern copy and its mirror) and the block.
    let built = 8000.0 + 3.0 * std::f64::consts::PI * 45.0 + 125.0;
    assert!((volume(&s) - built).abs() < 0.05, "{}", volume(&s));
    let before = (s.doc.to_json(), s.undo.len());
    // Each move puts a copy ahead of Boss: refused, naming the copy and Boss, and nothing changes.
    for (cmd, params, ahead) in [
        ("timeline.reorder", json!({"feature": "Pat", "position": 1}), &["Pat"][..]),
        ("timeline.reorder", json!({"feature": "Mir", "position": 1}), &["Mir"][..]),
        ("timeline.reorder", json!({"feature": "Boss", "position": 2}), &["Pat"][..]),
        ("timeline.reorder", json!({"feature": "Boss", "position": 4}), &["Pat", "Mir"][..]),
        ("timeline.reorder_many", json!({"features": ["Pat", "Mir"], "position": 1}), &["Pat", "Mir"][..]),
        ("timeline.reorder_many", json!({"features": ["Boss"], "position": 5}), &["Pat", "Mir"][..]),
    ] {
        let e = s.execute(cmd, &params).unwrap_err().to_string();
        for copy in ahead {
            assert!(e.contains(&format!("{copy} uses Boss")), "{cmd} {params}: {e}");
        }
        assert_eq!((s.doc.to_json(), s.undo.len()), before, "{cmd} {params}: a refused move changes nothing");
    }
    assert_eq!(names(&s), ["Box", "Boss", "Pat", "Mir", "Block"]);
    // With `allow_errors` the move is made, and the reply says which feature now comes too early.
    let moved = run(&mut s, "timeline.reorder", json!({"feature": "Pat", "position": 1, "allow_errors": true}));
    assert_eq!(moved["broken"][0]["feature"], "Pat", "{moved}");
    assert!(moved["broken"][0]["error"].as_str().is_some_and(|e| e.contains("Boss")), "{moved}");
    assert_eq!(names(&s), ["Box", "Pat", "Boss", "Mir", "Block"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(names(&s), ["Box", "Boss", "Pat", "Mir", "Block"]);
    // Moves that keep each copy after Boss are made as before.
    run(&mut s, "timeline.reorder", json!({"feature": "Block", "position": 0}));
    run(&mut s, "timeline.reorder", json!({"feature": "Pat", "position": 4}));
    run(&mut s, "timeline.reorder_many", json!({"features": ["Mir"], "position": 5}));
    assert_eq!(names(&s), ["Block", "Box", "Boss", "Pat", "Mir"]);
    assert!((volume(&s) - built).abs() < 0.05, "{}", volume(&s));
}

/// #9622: a move the build check already refuses keeps its message, word for word, when it also
/// puts a feature ahead of one it uses. Peg (a new body) moved to the end breaks Clip, which moves
/// the body Peg, and puts Pat, its pattern, ahead of it. The refusal names Clip only, as before the
/// check; with `allow_errors` the reply lists both.
#[test]
fn reorder_refused_by_the_build_check_keeps_its_message_when_it_also_puts_a_copy_ahead() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "center": [0, 0, 5], "name": "Box"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 3, "height": 5, "base": [-10, 0, 10], "operation": "new_body", "body_name": "Peg", "name": "Peg"}),
    );
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Peg"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10, "name": "Pat"}));
    run(&mut s, "solid.move", json!({"bodies": ["Peg"], "translate": [0, 0, 20], "name": "Clip"}));
    let names = |s: &Session| s.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
    let before = (s.doc.to_json(), s.undo.len());
    let moves =
        [("timeline.reorder", json!({"feature": "Peg", "position": 3})), ("timeline.reorder_many", json!({"features": ["Peg"], "position": 4}))];
    let refusals: Vec<String> = moves.iter().map(|(cmd, params)| s.execute(cmd, params).unwrap_err().to_string()).collect();
    assert_eq!(
        refusals,
        [
            "invalid parameters for `timeline.reorder`: moving Peg there breaks Clip (unknown body `Peg`)",
            "invalid parameters for `timeline.reorder_many`: moving the selected features there breaks Clip (unknown body `Peg`)",
        ]
    );
    assert_eq!((s.doc.to_json(), s.undo.len()), before, "a refused move changes nothing");
    for (cmd, params) in moves {
        let mut anyway = params.clone();
        anyway["allow_errors"] = json!(true);
        let moved = run(&mut s, cmd, anyway);
        assert_eq!(names(&s), ["Box", "Pat", "Clip", "Peg"], "{cmd}");
        let broken: Vec<&str> = moved["broken"].as_array().unwrap().iter().filter_map(|b| b["feature"].as_str()).collect();
        assert_eq!(broken, ["Clip", "Pat"], "{cmd}: {moved}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(names(&s), ["Box", "Peg", "Pat", "Clip"], "{cmd}");
    }
}

/// #9622, on purpose: a construction a Move carries (`carry`) or leaves behind (`leave`) is one of
/// that Move's inputs. Moved after the Move, it was built after it, so the Move no longer carried it
/// (the pole stayed at x = 0 instead of following the plate to x = 10) and nothing said so. Such a
/// move is refused now, naming both, and nothing changes; taking the construction out of the Move's
/// list first still gives that order.
#[test]
fn reorder_refuses_to_put_a_construction_a_move_carries_or_leaves_after_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Plate", "name": "Box"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 10]}, "name": "Pole"}));
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [10, 0, 0], "carry": ["Pole"], "name": "Shift"}));
    let before = (s.doc.to_json(), s.undo.len());
    let e = s.execute("timeline.reorder", &json!({"feature": "Pole", "position": 2})).unwrap_err().to_string();
    assert!(e.contains("Shift uses Pole, so it must come after it"), "{e}");
    assert_eq!((s.doc.to_json(), s.undo.len()), before, "a refused move changes nothing");

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Plate", "name": "Box"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [5, 5, 10]}, "offset": 2, "name": "Above"}));
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [0, 0, 5], "leave": ["Above"], "name": "Lift"}));
    let before = (s.doc.to_json(), s.undo.len());
    let e = s.execute("timeline.reorder", &json!({"feature": "Above", "position": 2})).unwrap_err().to_string();
    assert!(e.contains("Lift uses Above, so it must come after it"), "{e}");
    assert_eq!((s.doc.to_json(), s.undo.len()), before, "a refused move changes nothing");
}

/// #9622, on purpose: a pattern is not moved above its seed while the seed is suppressed either.
/// The suppressed seed builds nothing, so the move would break nothing that shows, but turning the
/// seed back on would leave the pattern copying a feature that comes after it, and turning it on
/// runs no reorder check.
#[test]
fn reorder_refuses_to_put_a_pattern_above_its_suppressed_seed() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "center": [0, 0, 5], "name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 5, "base": [-10, 0, 10], "operation": "join", "name": "Boss"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Boss"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10, "name": "Pat"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Boss", "suppressed": true}));
    let before = (s.doc.to_json(), s.undo.len());
    let e = s.execute("timeline.reorder", &json!({"feature": "Pat", "position": 1})).unwrap_err().to_string();
    assert!(e.contains("Pat uses Boss, so it must come after it"), "{e}");
    assert_eq!((s.doc.to_json(), s.undo.len()), before, "a refused move changes nothing");
    run(&mut s, "timeline.suppress", json!({"feature": "Boss", "suppressed": false}));
    let names = s.doc.features.iter().map(|f| f.name.as_str()).collect::<Vec<_>>();
    assert_eq!(names, ["Box", "Boss", "Pat"]);
}

/// #9622 with #9748: a feature named in another feature (a frame corner member) is found as
/// commands find names, an exact name before the id the text reads as. A frame called by the id
/// of the box before it (say "1") keeps its own name on a corner member, as a saved design may.
/// That name is the frame itself, not the box, so moving the frame and its sketch above the box
/// puts nothing ahead of what it uses.
#[test]
fn reorder_reads_a_named_member_that_looks_like_an_id_as_the_name() {
    let mut s = Session::default();
    let block = run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [500, 0, 0], "name": "Block"}))["feature"]
        .as_u64()
        .unwrap();
    let name = block.to_string();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [300, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 200]], "ids": ["l2"]}));
    run(&mut s, "sketch.finish", json!({}));
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    let frame = run(&mut s, "frame.member", json!({"sketch": "L", "profile": tube, "corner": "butt", "name": name}))["feature"].as_u64().unwrap();
    assert_eq!(s.doc.feature(frame).unwrap().name, name);
    run(&mut s, "timeline.edit", json!({"feature": frame, "set": {"corners": [{"members": ["l2", "l1"], "kind": "butt"}]}}));
    // A saved design may keep the frame's own name on its member; `timeline.edit` drops it.
    let saved = s.doc.to_json();
    let edited = saved.replacen(r#""line": "l2""#, &format!(r#""feature": "{name}", "line": "l2""#), 1);
    assert_ne!(edited, saved);
    let mut s = Session::new(solidcraft_doc::Document::from_json(&edited).unwrap());
    assert_eq!(s.doc.feature(frame).unwrap().kind.referenced_feature_names(), [name.as_str()], "the frame's corner names it");
    assert_eq!(s.model.result(frame).and_then(|r| r.error.clone()), None, "a member named by its own frame builds");
    let sketch = s.doc.features.iter().find(|f| f.name == "L").unwrap().id;
    let moved = s.execute("timeline.reorder_many", &json!({"features": [sketch, frame], "position": 0}));
    assert!(moved.is_ok(), "{moved:?}");
    let order = s.doc.features.iter().map(|f| f.id).collect::<Vec<_>>();
    assert_eq!(order, [sketch, frame, block]);
}

/// A model parameter named on a segment's height stays on that stretch when the feature is
/// redefined with a stretch inserted before it (#5927, #5928): each segment input is keyed by its
/// edge and segment, so the name cannot land on another stretch that shares the "Segment height"
/// label. The corner relief's name keeps its own input too.
#[test]
fn redefining_a_segmented_flange_keeps_a_named_height_on_its_stretch() {
    fn value(s: &mut Session, name: &str) -> f64 {
        let list = run(s, "parameters.list", json!({}));
        list["parameters"].as_array().and_then(|a| a.iter().find(|p| p["name"] == name)).and_then(|p| p["value"].as_f64()).unwrap_or(f64::NAN)
    }
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","active":true}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[200,100]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch":"Base"}));
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
            {"from":0,"to":0.5,"height":"20 mm"},{"from":0.5,"to":1,"height":"15 mm"}]}],
            "height":"20 mm","angle":"90 deg","corner_relief":"2 mm","name":"Lip"}),
    );
    // The model parameter of each segment height, in input order, and the corner relief's.
    let (heights, relief) = {
        let f = s.doc.find_feature("Lip").unwrap();
        let inputs = f.kind.inputs();
        let heights: Vec<String> =
            inputs.iter().enumerate().filter(|(_, (label, _, _))| *label == "Segment height").map(|(i, _)| f.param_names[i].clone()).collect();
        let relief = inputs.iter().position(|(label, _, _)| *label == "Corner relief").map(|i| f.param_names[i].clone()).unwrap();
        (heights, relief)
    };
    assert_eq!(heights.len(), 2, "{heights:?}");
    run(&mut s, "parameters.rename", json!({"name": heights[1], "new_name": "Tall"}));
    run(&mut s, "parameters.rename", json!({"name": relief, "new_name": "Relief"}));
    assert_eq!(value(&mut s, "Tall"), 15.0);
    assert_eq!(value(&mut s, "Relief"), 2.0);
    // A stretch inserted before the named one: the name stays on the 15 mm stretch.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Lip","command":"sheet.flange","params":{
            "type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0,"to":0.25,"height":"20 mm"},
                {"from":0.25,"to":0.5,"height":"20 mm"},
                {"from":0.5,"to":1,"height":"15 mm"}]}],
            "height":"20 mm","angle":"90 deg","corner_relief":"2 mm"}}),
    );
    assert_eq!(value(&mut s, "Tall"), 15.0, "the name reads the stretch it was put on");
    assert_eq!(value(&mut s, "Relief"), 2.0, "the corner relief keeps its own name");
    let f = s.doc.find_feature("Lip").unwrap();
    let inputs = f.kind.inputs();
    let named: Vec<(String, String)> = inputs
        .iter()
        .enumerate()
        .filter(|(_, (label, _, _))| *label == "Segment height")
        .map(|(i, (_, expression, _))| (f.param_names[i].clone(), expression.clone()))
        .collect();
    assert!(named.iter().any(|(name, expression)| name == "Tall" && expression == "15 mm"), "{named:?}");
    let relief_index = inputs.iter().position(|(label, _, _)| *label == "Corner relief").unwrap();
    assert_eq!(f.param_names[relief_index], "Relief");
}

/// #31498: an Edge Flange on the two long edges of a 100 × 50 base flange, then the sketch's
/// width parameter W changed to 80, which moves those edges from y = ±25 to ±40: the rebuild finds
/// them by name. Its window sends the edges back at the points they were picked at, and the edit
/// was refused ("no free edge of the sheet lies at (0.000, -25.000, 2.500)"). The edit finds the
/// edges where they are now, whether a point comes as [x, y, z] or {x, y, z}: the flange is 25
/// high, on the edges at y = ±40.
#[test]
fn redefining_an_edge_flange_after_its_edges_moved_finds_them_where_they_are() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
    run(&mut s, "parameters.add", json!({"name":"L","expression":"100"}));
    run(&mut s, "parameters.add", json!({"name":"W","expression":"50"}));
    run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command":"sketch.rectangle.center","params":{"center":[0,0],"corner":[50,25]},"dimensions":{"width":"L","height":"W"}}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch":"Base","body_name":"Panel"}));
    let edges = json!([[0, -25, 2.5], [0, 25, 2.5]]);
    run(&mut s, "sheet.flange", json!({"edges":edges,"height":20,"angle":"90 deg","position":"inside","body":"Panel","name":"Lips"}));
    run(&mut s, "parameters.change", json!({"name":"W","expression":"80"}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Lips","command":"sheet.flange","params":{
            "flip":false,"type":"edge","angle":"90 deg","edges":[{"x":0,"y":-25,"z":2.5},[0, 25, 2.5]],"height":"25 mm","position":"inside"}}),
    );
    let f = s.doc.find_feature("Lips").unwrap();
    let solidcraft_doc::FeatureKind::SheetFlange { edges, height, .. } = &f.kind else { panic!("{:?}", f.kind) };
    assert_eq!(height.as_str(), "25 mm");
    let ys: Vec<f64> = edges.iter().map(|e| e.point.0.y).collect();
    assert!(ys.len() == 2 && (ys[0] + 40.0).abs() < 1e-6 && (ys[1] - 40.0).abs() < 1e-6, "{ys:?}");
    // The same as picking the edges where they are now.
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({"bodies":["Panel"]}))["total"]["volume_mm3"].as_f64().unwrap();
    let got = volume(&mut s);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Lips","command":"sheet.flange","params":{
            "flip":false,"type":"edge","angle":"90 deg","edges":[[0, -40, 2.5], [0, 40, 2.5]],"height":"25 mm","position":"inside"}}),
    );
    let want = volume(&mut s);
    assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
}

/// An Edge Flange's saved points sent again by `timeline.edit` after an earlier change mean the edges
/// the flange is on, as they do for its window (#31498). On a 100 × 60 base flange, a lip on the far
/// edge picked at (70, 60): with the sketch then 70 wide and 80 deep, that point lies on the right
/// edge. The lip stays on the far edge. It moved to the right edge, and where no edge lay at the
/// saved point the edit was refused ("pick a free edge of the sheet").
#[test]
fn editing_an_edge_flange_with_its_saved_points_keeps_it_on_its_edge() {
    let base = |width: &str, depth: &str| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
        run(&mut s, "parameters.add", json!({"name":"W","expression":width}));
        run(&mut s, "parameters.add", json!({"name":"D","expression":depth}));
        run(
            &mut s,
            "sketch.draw.dimensioned",
            json!({"command":"sketch.rectangle.two_point","params":{"p0":[0,0],"p1":[100,60]},"dimensions":{"width":"W","height":"D"}}),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch":"Base","body_name":"Panel"}));
        s
    };
    let lip = |s: &mut Session, at: Value| {
        run(s, "sheet.flange", json!({"edges":[at],"height":10,"angle":"90 deg","body":"Panel","name":"Lip"}));
    };
    let shape = |s: &mut Session| {
        let body = run(s, "inspect.measure", json!({}))["bodies"][0].clone();
        (body["volume_mm3"].as_f64().unwrap(), body["bbox"].clone())
    };
    for (width, depth) in [("70", "80"), ("100", "80")] {
        let mut s = base("100", "60");
        lip(&mut s, json!([70, 60, 2]));
        run(&mut s, "parameters.change", json!({"name":"W","expression":width}));
        run(&mut s, "parameters.change", json!({"name":"D","expression":depth}));
        let names = s.doc.find_feature("Lip").unwrap().edge_names.clone();
        let before = shape(&mut s);
        // Alone, and with a new height, as a script re-sends the definition it read.
        run(&mut s, "timeline.edit", json!({"feature":"Lip","set":{"edges":[{"point":[70,60,2]}]}}));
        assert_eq!(s.doc.find_feature("Lip").unwrap().edge_names, names, "{width} x {depth}");
        assert_eq!(shape(&mut s), before, "{width} x {depth}");
        run(&mut s, "timeline.edit", json!({"feature":"Lip","set":{"edges":[{"point":[70,60,2]}],"height":"12 mm"}}));
        assert_eq!(s.doc.find_feature("Lip").unwrap().edge_names, names, "{width} x {depth}");
        // The same as a lip made 12 high on the far edge where it is now.
        let mut fresh = base(width, depth);
        lip(&mut fresh, json!([35, depth.parse::<f64>().unwrap(), 2]));
        run(&mut fresh, "timeline.edit", json!({"feature":"Lip","set":{"height":"12 mm"}}));
        let (got, want) = (shape(&mut s), shape(&mut fresh));
        assert!((got.0 - want.0).abs() < 1e-6 * want.0, "{got:?} vs {want:?}");
        assert_eq!(got.1, want.1, "{width} x {depth}");
    }
    // A point the edit moved is its own pick: the right edge.
    let mut s = base("100", "60");
    lip(&mut s, json!([70, 60, 2]));
    let names = s.doc.find_feature("Lip").unwrap().edge_names.clone();
    run(&mut s, "timeline.edit", json!({"feature":"Lip","set":{"edges":[{"point":[100,30,2]}]}}));
    assert_ne!(s.doc.find_feature("Lip").unwrap().edge_names, names);
}

/// A name follows the material it was given to, not the order of the input list: deleting one of two
/// named stretches keeps the survivor's own name, drops the deleted stretch's, and an expression that
/// reads the survivor's name still reads its height. A deleted stretch's name never lands on a
/// stretch whose value came from elsewhere (#5927, #5928).
#[test]
fn deleting_a_stretch_keeps_the_surviving_stretches_own_name() {
    fn param(s: &mut Session, name: &str) -> Value {
        let list = run(s, "parameters.list", json!({}));
        list["parameters"].as_array().and_then(|a| a.iter().find(|p| p["name"] == name)).cloned().unwrap_or(Value::Null)
    }
    fn has(s: &mut Session, name: &str) -> bool {
        param(s, name)["value"].as_f64().is_some()
    }
    fn input_row(s: &mut Session, feature: &str, input: &str) -> Value {
        let list = run(s, "parameters.list", json!({}));
        list["parameters"].as_array().and_then(|a| a.iter().find(|p| p["feature"] == feature && p["input"] == input)).cloned().unwrap_or(Value::Null)
    }
    // The name on each "Segment height" input of `Lip`, in the walk's order.
    fn segment_names(s: &mut Session) -> Vec<(String, String)> {
        let f = s.doc.find_feature("Lip").unwrap();
        f.kind
            .inputs()
            .iter()
            .enumerate()
            .filter(|(_, (label, _, _))| *label == "Segment height")
            .map(|(i, (_, expression, _))| (f.param_names[i].clone(), expression.clone()))
            .collect()
    }
    // A 200 × 100 base, a two-stretch flange on its y = 0 edge with each height named, and a flange on
    // the opposite edge whose height reads one of those names.
    fn built(heights: [&str; 2], spans: [f64; 2], reader: &str) -> Session {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","active":true}));
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[200,100]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch":"Base"}));
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0,"to":spans[0],"height":heights[0]},
                {"from":spans[0],"to":1,"height":heights[1]}]}],
                "height":"20 mm","angle":"90 deg","name":"Lip"}),
        );
        let names: Vec<String> = segment_names(&mut s).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        run(&mut s, "parameters.rename", json!({"name": names[0], "new_name": "Short"}));
        run(&mut s, "parameters.rename", json!({"name": names[1], "new_name": "Tall"}));
        run(&mut s, "sheet.flange", json!({"edges":[[100,100,2]],"height":reader,"angle":"90 deg","name":"Reader"}));
        s
    }
    let redefine = |s: &mut Session, segments: Value| {
        run(
            s,
            "timeline.redefine",
            json!({"feature":"Lip","command":"sheet.flange","params":{
                "type":"edge","edges":[{"point":[100,0,2],"segments":segments}],
                "height":"20 mm","angle":"90 deg"}}),
        );
    };
    // Deleting the first stretch: the survivor is the 15 mm stretch, and keeps its own name.
    let mut s = built(["20 mm", "15 mm"], [0.5, 1.0], "Tall");
    assert_eq!(param(&mut s, "Short")["value"].as_f64(), Some(20.0));
    assert_eq!(param(&mut s, "Tall")["value"].as_f64(), Some(15.0));
    redefine(&mut s, json!([{"from":0,"to":1,"height":"15 mm"}]));
    assert_eq!(segment_names(&mut s), [("Tall".to_string(), "15 mm".to_string())], "the survivor keeps its own name");
    assert!(has(&mut s, "Tall") && !has(&mut s, "Short"), "the deleted stretch's name is gone: {:?}", run(&mut s, "parameters.list", json!({})));
    let reader = input_row(&mut s, "Reader", "Height");
    assert_eq!(reader["expression"], "Tall");
    assert_eq!(reader["value"].as_f64(), Some(15.0), "an expression reading Tall still reads the survivor's height: {reader}");
    assert!(reader["error"].is_null(), "{reader}");
    // Deleting the second stretch: the survivor is the 20 mm stretch, and keeps its own name.
    let mut s = built(["20 mm", "15 mm"], [0.5, 1.0], "Short");
    redefine(&mut s, json!([{"from":0,"to":1,"height":"20 mm"}]));
    assert_eq!(segment_names(&mut s), [("Short".to_string(), "20 mm".to_string())], "the survivor keeps its own name");
    assert!(has(&mut s, "Short") && !has(&mut s, "Tall"), "{:?}", run(&mut s, "parameters.list", json!({})));
    let reader = input_row(&mut s, "Reader", "Height");
    assert_eq!(reader["expression"], "Short");
    assert_eq!(reader["value"].as_f64(), Some(20.0), "an expression reading Short still reads the survivor's height: {reader}");
    // A merge whose surviving value came from the first stretch: it keeps the first stretch's name
    // even though the second stretch's span is the larger part of the merged stretch.
    let mut s = built(["20 mm", "15 mm"], [0.25, 1.0], "Short");
    redefine(&mut s, json!([{"from":0,"to":1,"height":"20 mm"}]));
    assert_eq!(segment_names(&mut s), [("Short".to_string(), "20 mm".to_string())], "the merged stretch keeps the name of the value it carries");
    assert!(has(&mut s, "Short") && !has(&mut s, "Tall"), "{:?}", run(&mut s, "parameters.list", json!({})));
    let reader = input_row(&mut s, "Reader", "Height");
    assert_eq!(reader["value"].as_f64(), Some(20.0), "{reader}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// Two edges of one flange, each split into stretches with named heights, swapped in the `edges`
/// list: each name stays on its own physical edge, the point the flange was made on, not on the
/// list position. Swapping moved the names between the edges' heights, so an expression reading the
/// 20 mm name read 15 mm (#5927, #5928).
#[test]
fn swapping_two_edges_keeps_each_named_height_on_its_own_edge() {
    fn param(s: &mut Session, name: &str) -> f64 {
        let list = run(s, "parameters.list", json!({}));
        list["parameters"].as_array().and_then(|a| a.iter().find(|p| p["name"] == name)).and_then(|p| p["value"].as_f64()).unwrap_or(f64::NAN)
    }
    fn segment_names(s: &mut Session) -> Vec<(String, String)> {
        let f = s.doc.find_feature("Bands").unwrap();
        f.kind
            .inputs()
            .iter()
            .enumerate()
            .filter(|(_, (label, _, _))| *label == "Segment height")
            .map(|(i, (_, expression, _))| (f.param_names[i].clone(), expression.clone()))
            .collect()
    }
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","active":true}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[200,100]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch":"Base"}));
    // Both edges are split at the same fractions; the y = 0 edge's first stretch is 20 mm, the
    // y = 100 edge's first is 15 mm.
    let front = json!({"point":[100,0,2],"segments":[
        {"from":0,"to":0.5,"height":"20 mm"},{"from":0.5,"to":1,"height":"15 mm"}]});
    let back = json!({"point":[100,100,2],"segments":[
        {"from":0,"to":0.5,"height":"15 mm"},{"from":0.5,"to":1,"height":"20 mm"}]});
    run(&mut s, "sheet.flange", json!({"type":"edge","edges":[front, back],"height":"20 mm","angle":"90 deg","name":"Bands"}));
    let names = segment_names(&mut s);
    assert_eq!(names.iter().map(|(_, expression)| expression.as_str()).collect::<Vec<_>>(), ["20 mm", "15 mm", "15 mm", "20 mm"], "{names:?}");
    run(&mut s, "parameters.rename", json!({"name": names[0].0, "new_name": "Front20"}));
    run(&mut s, "parameters.rename", json!({"name": names[2].0, "new_name": "Back15"}));
    assert_eq!((param(&mut s, "Front20"), param(&mut s, "Back15")), (20.0, 15.0));
    // The same two edges, swapped in the list: the physical edges did not change.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Bands","command":"sheet.flange","params":{
            "type":"edge","edges":[back, front],"height":"20 mm","angle":"90 deg"}}),
    );
    assert_eq!(param(&mut s, "Front20"), 20.0, "the name on the y = 0 edge's 20 mm stretch now reads another height: {:?}", segment_names(&mut s));
    assert_eq!(param(&mut s, "Back15"), 15.0, "the name on the y = 100 edge's 15 mm stretch now reads another height: {:?}", segment_names(&mut s));
    let names = segment_names(&mut s);
    assert!(names.iter().any(|(name, expression)| name == "Front20" && expression == "20 mm"), "{names:?}");
    assert!(names.iter().any(|(name, expression)| name == "Back15" && expression == "15 mm"), "{names:?}");
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
}

/// An edge-level height name follows the edge it was put on, by the pick point its key carries:
/// deleting one edge and inserting another in the same redefine must not put the deleted edge's
/// name on the new edge's height, which matched by label and kind alone (#5927, #5928).
#[test]
fn deleting_an_edge_does_not_move_its_named_height_to_another_edge() {
    fn param(s: &mut Session, name: &str) -> Value {
        let list = run(s, "parameters.list", json!({}));
        list["parameters"].as_array().and_then(|a| a.iter().find(|p| p["name"] == name)).cloned().unwrap_or(Value::Null)
    }
    // The name on each "Edge height" input of `Bands`, in the walk's order.
    fn edge_names(s: &mut Session) -> Vec<(String, String)> {
        let f = s.doc.find_feature("Bands").unwrap();
        f.kind
            .inputs()
            .iter()
            .enumerate()
            .filter(|(_, (label, _, _))| *label == "Edge height")
            .map(|(i, (_, expression, _))| (f.param_names[i].clone(), expression.clone()))
            .collect()
    }
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","active":true}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[200,100]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch":"Base"}));
    // Two edges with their own heights: 20 mm on the y = 0 edge, 15 mm on the y = 100 edge.
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"height":"20 mm"},{"point":[100,100,2],"height":"15 mm"}],
            "height":"20 mm","angle":"90 deg","name":"Bands"}),
    );
    let names = edge_names(&mut s);
    assert_eq!(names.iter().map(|(_, expression)| expression.as_str()).collect::<Vec<_>>(), ["20 mm", "15 mm"], "{names:?}");
    run(&mut s, "parameters.rename", json!({"name": names[0].0, "new_name": "Front20"}));
    run(&mut s, "parameters.rename", json!({"name": names[1].0, "new_name": "Back15"}));
    assert_eq!((param(&mut s, "Front20")["value"].as_f64(), param(&mut s, "Back15")["value"].as_f64()), (Some(20.0), Some(15.0)));
    // The y = 0 edge is deleted and an edge on the x = 0 edge is inserted in the same redefine.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Bands","command":"sheet.flange","params":{
            "type":"edge","edges":[{"point":[100,100,2],"height":"15 mm"},{"point":[0,50,2],"height":"25 mm"}],
            "height":"20 mm","angle":"90 deg"}}),
    );
    assert_eq!(param(&mut s, "Back15")["value"].as_f64(), Some(15.0), "the surviving edge keeps its own name");
    assert!(param(&mut s, "Front20")["value"].is_null(), "the deleted edge's name is gone: {:?}", run(&mut s, "parameters.list", json!({})));
    let names = edge_names(&mut s);
    assert_eq!(names.iter().map(|(_, expression)| expression.as_str()).collect::<Vec<_>>(), ["15 mm", "25 mm"], "{names:?}");
    assert!(names.iter().any(|(name, expression)| name == "Back15" && expression == "15 mm"), "{names:?}");
    assert!(names.iter().all(|(name, _)| name != "Front20"), "the new edge's height took the deleted edge's name: {names:?}");
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
}

/// #25340: `sheet.flange` is one command with base, contour and edge forms; `timeline.redefine`
/// accepts switching between them while still refusing unrelated feature kinds.
#[test]
fn redefine_sheet_flange_switches_between_contour_and_base_forms() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","active":true}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
    let sketch = s.doc.find_feature("Base").unwrap().id;
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[80,40]}));
    run(&mut s, "sketch.finish", json!({}));
    let curves: Vec<String> = s.model.state().sketch(sketch).unwrap().sketch.curves.iter().take(2).map(|c| c.id.clone()).collect();
    let flange =
        run(&mut s, "sheet.flange", json!({"type":"contour","sketch":sketch,"curves":curves,"distance":"30 mm"}))["feature"].as_u64().unwrap();
    assert!(matches!(s.doc.feature(flange).unwrap().kind, solidcraft_doc::FeatureKind::SheetContour { .. }));
    let orig_body = s.doc.feature(flange).unwrap().body_names.clone();

    // Exact #25340 flow: change sheet metal rule, then redefine ContourFlange1 to a base flange.
    run(&mut s, "sheet.manage_rules", json!({"name":"ST3","thickness":"3 mm","k_factor":0.44,"bend_radius":"2 mm","active":true}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":flange,"command":"sheet.flange","params":{"type":"base","sketch":sketch,"profiles":[0],"flip":false,"exact_regions":true}}),
    );
    assert!(matches!(s.doc.feature(flange).unwrap().kind, solidcraft_doc::FeatureKind::SheetBase { .. }));
    assert_eq!(s.doc.feature(flange).unwrap().body_names, orig_body, "body name stays stable across flange form change");
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");

    // And back from SheetBase to SheetContour, plus undo/redo roundtrip.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":flange,"command":"sheet.flange","params":{"type":"contour","sketch":sketch,"curves":curves,"distance":"25 mm"}}),
    );
    assert!(matches!(s.doc.feature(flange).unwrap().kind, solidcraft_doc::FeatureKind::SheetContour { .. }));
    run(&mut s, "edit.undo", json!({}));
    assert!(matches!(s.doc.feature(flange).unwrap().kind, solidcraft_doc::FeatureKind::SheetBase { .. }));
    run(&mut s, "edit.redo", json!({}));
    assert!(matches!(s.doc.feature(flange).unwrap().kind, solidcraft_doc::FeatureKind::SheetContour { .. }));

    // Unrelated commands are still rejected.
    let err = s
        .execute("timeline.redefine", &json!({"feature":flange,"command":"solid.extrude","params":{"sketch":sketch,"distance":"10 mm"}}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("is not a solid.extrude feature"), "{err}");
}

/// A pick point that moves by a hair still names the same edge: the height named on that edge, and
/// an expression reading it downstream, keep their values. Matching the point by its f64 bits gave
/// every key a new identity, so the edge's inputs fell back to the constructor's names and the
/// expression that read the user's name broke (#5927, #5928).
#[test]
fn a_pick_point_that_moves_a_hair_keeps_the_edges_name() {
    fn param(s: &mut Session, name: &str) -> Value {
        let list = run(s, "parameters.list", json!({}));
        list["parameters"].as_array().and_then(|a| a.iter().find(|p| p["name"] == name)).cloned().unwrap_or(Value::Null)
    }
    fn input_row(s: &mut Session, feature: &str, input: &str) -> Value {
        let list = run(s, "parameters.list", json!({}));
        list["parameters"].as_array().and_then(|a| a.iter().find(|p| p["feature"] == feature && p["input"] == input)).cloned().unwrap_or(Value::Null)
    }
    // The name on each "Edge height" input of `Bands`, in the walk's order.
    fn edge_names(s: &mut Session) -> Vec<(String, String)> {
        let f = s.doc.find_feature("Bands").unwrap();
        f.kind
            .inputs()
            .iter()
            .enumerate()
            .filter(|(_, (label, _, _))| *label == "Edge height")
            .map(|(i, (_, expression, _))| (f.param_names[i].clone(), expression.clone()))
            .collect()
    }
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","active":true}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[200,100]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch":"Base"}));
    // Two edges with their own heights: 20 mm on the y = 0 edge, 15 mm on the y = 100 edge.
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"height":"20 mm"},{"point":[100,100,2],"height":"15 mm"}],
            "height":"20 mm","angle":"90 deg","name":"Bands"}),
    );
    let names = edge_names(&mut s);
    assert_eq!(names.iter().map(|(_, expression)| expression.as_str()).collect::<Vec<_>>(), ["20 mm", "15 mm"], "{names:?}");
    run(&mut s, "parameters.rename", json!({"name": names[0].0, "new_name": "Front20"}));
    run(&mut s, "parameters.rename", json!({"name": names[1].0, "new_name": "Back15"}));
    // A later flange whose height reads the named edge's height.
    run(&mut s, "sheet.flange", json!({"edges":[[0,50,2]],"height":"Front20","angle":"90 deg","name":"Reader"}));
    assert_eq!(param(&mut s, "Front20")["value"].as_f64(), Some(20.0), "{:?}", run(&mut s, "parameters.list", json!({})));
    let reader = input_row(&mut s, "Reader", "Height");
    assert_eq!(reader["expression"], "Front20");
    assert_eq!(reader["value"].as_f64(), Some(20.0), "{reader}");
    // The same physical edge picked a hair away: only the pick point moves.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Bands","command":"sheet.flange","params":{
            "type":"edge","edges":[{"point":[100.001,0,2],"height":"20 mm"},{"point":[100,100,2],"height":"15 mm"}],
            "height":"20 mm","angle":"90 deg"}}),
    );
    let names = edge_names(&mut s);
    assert_eq!(
        names,
        [("Front20".to_string(), "20 mm".to_string()), ("Back15".to_string(), "15 mm".to_string())],
        "the edge whose pick moved lost its name: {names:?}"
    );
    assert_eq!(param(&mut s, "Front20")["value"].as_f64(), Some(20.0), "the named height is gone: {:?}", run(&mut s, "parameters.list", json!({})));
    assert_eq!(param(&mut s, "Back15")["value"].as_f64(), Some(15.0), "the other edge's name moved: {:?}", run(&mut s, "parameters.list", json!({})));
    let reader = input_row(&mut s, "Reader", "Height");
    assert_eq!(reader["expression"], "Front20");
    assert_eq!(reader["value"].as_f64(), Some(20.0), "the expression reading Front20 broke: {reader}");
    assert!(reader["error"].is_null(), "{reader}");
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
}

/// A stretch's name follows its edge through a pick point that moved by a hair, and an edge
/// inserted in the same redefine keeps the constructor's name rather than taking a name that
/// belongs to another edge or stretch (#5927, #5928).
#[test]
fn a_pick_point_that_moves_a_hair_keeps_its_stretches_name_and_a_new_edge_keeps_its_own() {
    fn param(s: &mut Session, name: &str) -> Value {
        let list = run(s, "parameters.list", json!({}));
        list["parameters"].as_array().and_then(|a| a.iter().find(|p| p["name"] == name)).cloned().unwrap_or(Value::Null)
    }
    fn input_row(s: &mut Session, feature: &str, input: &str) -> Value {
        let list = run(s, "parameters.list", json!({}));
        list["parameters"].as_array().and_then(|a| a.iter().find(|p| p["feature"] == feature && p["input"] == input)).cloned().unwrap_or(Value::Null)
    }
    // The names and expressions of `Lip`'s inputs with `label`, in the walk's order.
    fn names(s: &mut Session, label: &str) -> Vec<(String, String)> {
        let f = s.doc.find_feature("Lip").unwrap();
        f.kind
            .inputs()
            .iter()
            .enumerate()
            .filter(|(_, (l, _, _))| *l == label)
            .map(|(i, (_, expression, _))| (f.param_names[i].clone(), expression.clone()))
            .collect()
    }
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","active":true}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[200,100]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch":"Base"}));
    let segments = json!([{"from":0,"to":0.5,"height":"20 mm"},{"from":0.5,"to":1,"height":"15 mm"}]);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"segments":segments}],
            "height":"20 mm","angle":"90 deg","name":"Lip"}),
    );
    let stretches = names(&mut s, "Segment height");
    assert_eq!(stretches.len(), 2, "{stretches:?}");
    run(&mut s, "parameters.rename", json!({"name": stretches[1].0, "new_name": "Tall"}));
    run(&mut s, "sheet.flange", json!({"edges":[[0,50,2]],"height":"Tall","angle":"90 deg","name":"Reader"}));
    assert_eq!(param(&mut s, "Tall")["value"].as_f64(), Some(15.0));
    // The y = 0 edge's pick moves by a hair and a genuinely different edge (y = 100) is inserted.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Lip","command":"sheet.flange","params":{
            "type":"edge","edges":[{"point":[100.001,0,2],"segments":segments},{"point":[100,100,2],"height":"25 mm"}],
            "height":"20 mm","angle":"90 deg"}}),
    );
    let stretches = names(&mut s, "Segment height");
    assert!(
        stretches.iter().any(|(name, expression)| name == "Tall" && expression == "15 mm"),
        "the stretch lost its name with the pick: {stretches:?}"
    );
    assert_eq!(
        param(&mut s, "Tall")["value"].as_f64(),
        Some(15.0),
        "the named stretch height is gone: {:?}",
        run(&mut s, "parameters.list", json!({}))
    );
    let reader = input_row(&mut s, "Reader", "Height");
    assert_eq!(reader["expression"], "Tall");
    assert_eq!(reader["value"].as_f64(), Some(15.0), "the expression reading Tall broke: {reader}");
    assert!(reader["error"].is_null(), "{reader}");
    // The inserted edge is its own edge: it took neither the moved edge's nor the stretch's name.
    let edges = names(&mut s, "Edge height");
    assert_eq!(edges.len(), 1, "the inserted edge's height is not one input: {edges:?}");
    assert_eq!(edges[0].1, "25 mm", "{edges:?}");
    assert!(edges[0].0 != "Tall", "the new edge took the stretch's name: {edges:?}");
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
}

// `selection.get`: the selection read back, resolved, without changing anything.

/// Rounding another edge renumbers the body's edges: the selected edge stays the selected edge.
#[test]
fn a_selected_edge_stays_selected_when_a_feature_renumbers_the_edges() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "A"}));
    run(&mut s, "select.set", json!({"items": [{"type": "edge", "body": "A", "point": [15, 0, 10]}]}));
    let picked = run(&mut s, "selection.get", json!({}))["items"][0]["name"].clone();
    run(&mut s, "solid.fillet", json!({"body": "A", "edges": [{"point": [0, 0, 5]}], "radius": 2}));
    let after = run(&mut s, "selection.get", json!({}))["items"][0].clone();
    assert_eq!(after["name"], picked, "{after}");
    assert_eq!(after["length_mm"].as_f64().map(f64::round), Some(28.0), "{after}");
    assert!(after["start"][0].as_f64().is_some_and(|x| (x - 2.0).abs() < 1e-6 || (x - 30.0).abs() < 1e-6), "{after}");
    // What reads the edge's number takes the same edge.
    run(&mut s, "select.parallel_edges", json!({}));

    // Picked near the end the round takes away: the point moves onto what is left of the edge.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "select.set", json!({"items": [{"type": "edge", "body": "A", "point": [0.5, 0, 10]}]}));
    // A plugin's commands run on a copy: it follows nothing, so the live session follows once.
    let mut copy = s.scratch();
    run(&mut copy, "solid.fillet", json!({"body": "A", "edges": [{"point": [0, 0, 5]}], "radius": 2}));
    assert_eq!(copy.selection, s.selection);
    run(&mut s, "solid.fillet", json!({"body": "A", "edges": [{"point": [0, 0, 5]}], "radius": 2}));
    let after = run(&mut s, "selection.get", json!({}))["items"][0].clone();
    assert_eq!(after["name"], picked, "{after}");
    assert!(after["point"][0].as_f64().is_some_and(|x| (x - 16.0).abs() < 1e-6), "{after}");
}

/// Suppressing or reordering holes renumbers the body's faces: a selected face stays that face, and
/// one whose hole is gone is deselected rather than meaning another hole's.
#[test]
fn a_selected_face_stays_selected_when_features_renumber_the_faces() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "A"}));
    let mut holes = Vec::new();
    for (position, diameter, depth) in [([8, 8, 10], 4, 5), ([20, 20, 10], 6, 7), ([32, 8, 10], 8, 3)] {
        let r = run(&mut s, "solid.hole", json!({"position": position, "diameter": diameter, "depth": depth}));
        holes.push(r["feature"].as_u64().unwrap());
    }
    // The floor of the middle hole, 6 mm across.
    let faces = run(&mut s, "model.faces", json!({"body": "A"}));
    let name = format!("F{}:bore:base", holes[1]);
    let floor = faces["faces"].as_array().unwrap().iter().find(|f| f["name"] == name.as_str()).unwrap().clone();
    run(&mut s, "select.set", json!({"items": [{"type": "face", "body": "A", "index": floor["index"], "point": floor["point"]}]}));
    let selected = |s: &mut Session| run(s, "selection.get", json!({}))["items"].as_array().unwrap().clone();
    for (command, params) in [
        ("timeline.suppress", json!({"feature": holes[0]})),
        ("timeline.suppress", json!({"feature": holes[0]})),
        ("timeline.reorder", json!({"feature": holes[2], "before": holes[0]})),
    ] {
        run(&mut s, command, params);
        let now = selected(&mut s);
        assert_eq!(now.len(), 1, "{command}: {now:?}");
        assert_eq!(now[0]["name"], name.as_str(), "{command}: {now:?}");
        assert!(close(&now[0]["area_mm2"], std::f64::consts::PI * 9.0), "{command}: {now:?}");
    }
    // A face split in two is still picked: the piece its point is on.
    let top = json!({"type": "face", "body": "A", "point": [35, 25, 10]});
    run(&mut s, "select.set", json!({"items": [top]}));
    let split = run(&mut s, "solid.split_face", json!({"body": "A", "faces": ["F1:+z"], "plane": {"origin": [27, 0, 0], "normal": [1, 0, 0]}}));
    let now = selected(&mut s);
    assert!(now.len() == 1 && now[0]["name"].as_str().is_some_and(|n| n.starts_with("F1:+z")), "{now:?}");
    assert!(now[0]["area_mm2"].as_f64().is_some_and(|a| a < 400.0), "{now:?}");
    // Split again, which rewrites the piece's name, and take that split away.
    let again =
        run(&mut s, "solid.split_face", json!({"body": "A", "faces": [now[0]["name"]], "plane": {"origin": [0, 20, 0], "normal": [0, 1, 0]}}));
    for step in [None, Some(again["feature"].clone())] {
        if let Some(feature) = step {
            run(&mut s, "timeline.suppress", json!({"feature": feature}));
        }
        let now = selected(&mut s);
        assert!(now.len() == 1 && now[0]["name"].as_str().is_some_and(|n| n.starts_with("F1:+z")), "{now:?}");
    }
    // And the whole face again without the split.
    run(&mut s, "timeline.suppress", json!({"feature": split["feature"]}));
    let now = selected(&mut s);
    assert!(now.len() == 1 && now[0]["name"] == "F1:+z", "{now:?}");
    // The selected face's hole goes: nothing is left selected.
    let faces = run(&mut s, "model.faces", json!({"body": "A"}));
    let floor = faces["faces"].as_array().unwrap().iter().find(|f| f["name"] == name.as_str()).unwrap().clone();
    run(&mut s, "select.set", json!({"items": [{"type": "face", "body": "A", "index": floor["index"], "point": floor["point"]}]}));
    run(&mut s, "timeline.suppress", json!({"feature": holes[1]}));
    let now = selected(&mut s);
    assert!(now.is_empty(), "{now:?}");
    // So is an edge: the rim of the third hole, 8 mm across.
    run(&mut s, "select.set", json!({"items": [{"type": "edge", "body": "A", "point": [36, 8, 10]}]}));
    assert_eq!(selected(&mut s).len(), 1);
    run(&mut s, "timeline.suppress", json!({"feature": holes[2]}));
    let now = selected(&mut s);
    assert!(now.is_empty(), "{now:?}");
}

fn close(v: &Value, want: f64) -> bool {
    v.as_f64().is_some_and(|x| (x - want).abs() < 1e-6)
}

fn close3(v: &Value, want: [f64; 3]) -> bool {
    v.as_array().is_some_and(|a| a.len() == 3 && a.iter().zip(want).all(|(x, w)| close(x, w)))
}

/// A 40 × 30 × 20 box with a Ø10 hole through it at (20, 15).
fn holed_box(s: &mut Session) -> String {
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(s, "solid.cylinder", json!({"radius": 5, "height": 22, "base": [20, 15, -1], "operation": "cut"}));
    s.model.state().bodies.first().unwrap().name.clone()
}

/// The face of the first body whose surface satisfies `want`, as a pick.
fn face_pick(s: &Session, want: impl Fn(solidcraft_kernel::FaceSurface) -> bool) -> Value {
    let st = s.model.state();
    let b = st.bodies.first().unwrap();
    let m = b.mesh();
    let n = m.tri_face.iter().map(|f| *f as usize + 1).max().unwrap();
    let f = (0..n).find(|&f| solidcraft_kernel::face_surface(&b.body, f).is_some_and(&want)).expect("face");
    let p = m.triangles.iter().zip(&m.tri_face).find(|(_, tf)| **tf as usize == f).and_then(|(t, _)| m.tri(t)).unwrap()[0];
    json!({"type": "face", "body": b.name, "index": f, "point": p})
}

/// The mesh edge all of whose points satisfy `on`, as a pick.
fn edge_pick(s: &Session, on: impl Fn(Vec3) -> bool) -> Value {
    let st = s.model.state();
    let b = st.bodies.first().unwrap();
    let m = b.mesh();
    let i = m.edges.iter().position(|e| e.iter().all(|p| on(*p))).expect("edge");
    let e = &m.edges[i];
    json!({"type": "edge", "body": b.name, "index": i, "point": e[e.len() / 2]})
}

#[test]
fn empty_selection_is_an_empty_list() {
    let mut s = Session::default();
    assert_eq!(run(&mut s, "selection.get", json!({})), json!({"count": 0, "items": []}));
    holed_box(&mut s);
    assert_eq!(run(&mut s, "selection.get", json!({"detail": false})), json!({"count": 0, "items": []}));
}

#[test]
fn faces_edges_and_bodies_are_resolved() {
    let mut s = Session::default();
    let body = holed_box(&mut s);
    let top = face_pick(&s, |f| matches!(f, solidcraft_kernel::FaceSurface::Plane { normal, .. } if normal.z > 0.99));
    let hole = face_pick(&s, |f| matches!(f, solidcraft_kernel::FaceSurface::Cylinder { .. }));
    // The top front edge: y = 0, z = 20, along X.
    let line = edge_pick(&s, |p| p.y.abs() < 1e-9 && (p.z - 20.0).abs() < 1e-9);
    // The hole's rim on the top face.
    let rim = edge_pick(&s, |p| (p.z - 20.0).abs() < 1e-9 && ((p.x - 20.0).det_hypot(p.y - 15.0) - 5.0).abs() < 1e-6);
    let items = json!([top, hole, line, rim, {"type": "body", "name": body}]);
    run(&mut s, "select.set", json!({ "items": items }));
    let revision = s.revision;
    let (undo, dirty, doc) = (s.undo.len(), s.is_dirty(), s.doc.clone());

    let r = run(&mut s, "selection.get", json!({}));
    assert_eq!(r["count"], 5, "{r}");
    let it = r["items"].as_array().unwrap();

    let top = &it[0];
    assert_eq!(top["kind"], "face");
    assert_eq!(top["type"], "face", "items keep the select.set form");
    assert_eq!(top["body"], json!(body));
    assert_eq!(top["surface"]["type"], "plane", "{top}");
    assert!(close3(&top["surface"]["normal"], [0.0, 0.0, 1.0]), "{top}");
    let area = 40.0 * 30.0 - std::f64::consts::PI * 25.0;
    assert!(top["area_mm2"].as_f64().is_some_and(|a| (a - area).abs() < area * 1e-3), "{top}");
    assert!(top["name"].as_str().is_some_and(|n| !n.is_empty()), "persistent face name: {top}");
    assert!(top["name_exact"].is_boolean());

    let hole = &it[1];
    assert_eq!(hole["surface"]["type"], "cylinder", "{hole}");
    assert!(close(&hole["surface"]["radius"], 5.0), "{hole}");
    assert!(hole["surface"]["axis"].as_array().is_some_and(|a| a[2].as_f64().is_some_and(|z| z.abs() > 0.999)), "{hole}");
    assert!(close(&hole["diameter"], 10.0), "{hole}");

    let line = &it[2];
    assert_eq!(line["kind"], "edge");
    assert_eq!(line["curve"], "line", "{line}");
    assert!(close(&line["length_mm"], 40.0), "{line}");
    let ends: Vec<f64> = [&line["start"], &line["end"]].iter().map(|p| p[0].as_f64().unwrap()).collect();
    assert!(ends.iter().any(|x| x.abs() < 1e-9) && ends.iter().any(|x| (x - 40.0).abs() < 1e-9), "{line}");
    assert!(line["name"].as_str().is_some_and(|n| n.contains('|')), "edge names join their faces' names: {line}");

    let rim = &it[3];
    assert_eq!(rim["curve"], "circle", "{rim}");
    assert!(close(&rim["radius"], 5.0), "{rim}");
    assert!(close3(&rim["center"], [20.0, 15.0, 20.0]), "{rim}");

    let b = &it[4];
    assert_eq!(b["kind"], "body");
    assert_eq!(b["name"], json!(body));
    let v = 40.0 * 30.0 * 20.0 - std::f64::consts::PI * 25.0 * 20.0;
    assert!(b["volume_mm3"].as_f64().is_some_and(|x| (x - v).abs() < v * 1e-2), "{b}");
    assert!(b["feature"]["name"].is_string(), "{b}");
    assert_eq!(b["visible"], true);
    assert!(b.get("component").is_none(), "no component outside an assembly");

    // Read-only: nothing changed.
    assert_eq!(s.revision, revision);
    assert_eq!(s.undo.len(), undo);
    assert_eq!(s.is_dirty(), dirty);
    assert!(std::sync::Arc::ptr_eq(&s.doc, &doc));
    assert_eq!(s.selection.len(), 5);

    // Without detail: identity only.
    let r = run(&mut s, "selection.get", json!({"detail": false}));
    let first = r["items"][0].as_object().unwrap();
    assert!(first.contains_key("index") && first.contains_key("point") && !first.contains_key("surface"), "{r}");
    // The items go straight back into select.set.
    let items: Vec<Value> = r["items"].as_array().unwrap().clone();
    run(&mut s, "select.clear", json!({}));
    run(&mut s, "select.set", json!({ "items": items }));
    assert_eq!(s.selection.len(), 5);
}

/// #34092: a barrel turned from an arc of radius 50 through (20, 0), its centre 30 past the axis:
/// its side is the lemon of a torus of ring radius 30 and tube radius 50. The kernel holds the
/// ring radius as -30; the selection gives it as 30, as inspect and measure do.
#[test]
fn a_barrels_side_is_a_torus_with_a_ring_radius_more_than_0() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[0, -15], [17.69696, -15]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [17.69696, -15], "through": [20, 0], "end": [17.69696, 15]}));
    run(&mut s, "sketch.line", json!({"points": [[17.69696, 15], [0, 15], [0, -15]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": "Z", "angle": "360 deg", "operation": "new", "body_name": "Barrel"}));
    let side = face_pick(&s, |f| matches!(f, solidcraft_kernel::FaceSurface::Torus { .. }));
    run(&mut s, "select.set", json!({ "items": [side] }));
    let r = run(&mut s, "selection.get", json!({}));
    let side = &r["items"][0]["surface"];
    assert_eq!(side["type"], "torus", "{r}");
    assert!(side["major_radius"].as_f64().is_some_and(|m| (m - 30.0).abs() < 1e-3), "{r}");
    assert!(side["minor_radius"].as_f64().is_some_and(|m| (m - 50.0).abs() < 1e-3), "{r}");
}

#[test]
fn sketch_entities_name_their_sketch() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 7}));
    let curve = r["created"]["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "select.set", json!({"items": [{"type": "sketch_curve", "id": curve}]}));
    let r = run(&mut s, "selection.get", json!({}));
    let it = &r["items"][0];
    assert_eq!(it["kind"], "sketch_curve");
    assert_eq!(it["entity"], "circle", "{it}");
    assert!(close(&it["radius"], 7.0), "{it}");
    assert_eq!(it["sketch"], json!(s.active_sketch.unwrap()), "{it}");
    assert!(it["sketch_name"].is_string());
    // What it returns goes back in as it is.
    run(&mut s, "select.set", json!({"items": [it.clone()]}));
    assert_eq!(run(&mut s, "selection.get", json!({}))["items"][0], *it);

    // A curve picked into a dialog names its sketch; the item keeps it.
    let sketch = s.active_sketch.unwrap();
    run(&mut s, "select.set", json!({"items": [{"type": "sketch_curve", "id": curve, "sketch": sketch}]}));
    let r = run(&mut s, "selection.get", json!({}));
    let it = &r["items"][0];
    assert_eq!((&it["sketch"], &it["entity"]), (&json!(sketch), &json!("circle")), "{it}");

    // A line's midpoint: named by its line, reported where it is.
    let r = run(&mut s, "sketch.line", json!({"points": [[2, 4], [12, 10]]}));
    let line = r["created"]["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "select.set", json!({"items": [{"type": "sketch_midpoint", "id": line}]}));
    let r = run(&mut s, "selection.get", json!({}));
    let it = &r["items"][0];
    assert_eq!(it["kind"], "sketch_midpoint", "{it}");
    assert_eq!(it["id"], json!(line), "{it}");
    assert_eq!(it["entity"], "midpoint", "{it}");
    assert!(close3(&it["position"], [7.0, 7.0, 0.0]), "{it}");
    assert_eq!(it["sketch"], json!(s.active_sketch.unwrap()), "{it}");
}

/// A sketch point selected with its `sketch` is that sketch's point, not one of the same id in
/// another sketch. In the sketch being edited, a point it has named with it is its own point, as
/// before; a point it hasn't keeps the sketch named and is never taken from another sketch.
#[test]
fn a_sketch_point_selected_with_its_sketch_is_that_sketchs_point() {
    let mut s = Session::default();
    let (first, second) = crate::measure_centre_tests::two_sketches_sharing_a_point_id(&mut s);
    let point = |sketch: u64, id: &str| json!({"items": [{"type": "sketch_point", "sketch": sketch, "id": id}]});

    run(&mut s, "select.set", point(first, "corner5"));
    let it = run(&mut s, "selection.get", json!({}))["items"][0].clone();
    let named = format!("{first}:corner5");
    assert_eq!((&it["id"], &it["sketch"]), (&json!(named), &json!(first)), "{it}");
    assert!(close3(&it["position"], [30.0, 40.0, 0.0]), "the first sketch's corner5, not the second's: {it}");
    // What it returns goes back in as it is.
    run(&mut s, "select.set", json!({"items": [it.clone()]}));
    assert_eq!(run(&mut s, "selection.get", json!({}))["items"][0], it);

    run(&mut s, "sketch.edit", json!({"sketch": first}));
    run(&mut s, "select.set", point(first, "corner5"));
    assert_eq!(s.selection, [Sel::SketchPoint { id: "corner5".into() }]);
    run(&mut s, "select.set", point(first, "corner9"));
    assert_eq!(s.selection, [Sel::SketchPoint { id: format!("{first}:corner9") }], "not the second sketch's corner9");
    // The second sketch has no corner1: Delete refuses it and the first's stays.
    let has = |s: &Session, id: &str| s.doc.sketch(first).is_ok_and(|sk| sk.point_index(id).is_some());
    let err = s.execute("selection.delete", &point(second, "corner1")).unwrap_err().to_string();
    assert!(err.contains("unknown sketch entity") && has(&s, "corner1"), "{err}");
    run(&mut s, "selection.delete", point(first, "corner1"));
    assert!(!has(&s, "corner1"));
}

/// A point selected with its `sketch` while editing that sketch in place keeps its sketch id
/// after `sketch.finish` instead of staying bare and resolving to a later sketch's point of the
/// same id (#32101).
#[test]
fn a_sketch_point_selected_during_in_place_edit_stays_that_sketchs_point_after_finish() {
    let mut s = Session::default();
    let (first, second) = crate::measure_centre_tests::two_sketches_sharing_a_point_id(&mut s);
    let named = format!("{first}:corner5");

    run(&mut s, "sketch.edit", json!({"sketch": first, "restore_marker": false}));
    run(&mut s, "select.set", json!({"items": [{"type": "sketch_point", "sketch": first, "id": "corner5"}]}));
    assert_eq!(s.selection, [Sel::SketchPoint { id: "corner5".into() }]);
    run(&mut s, "sketch.finish", json!({}));

    let it = run(&mut s, "selection.get", json!({}))["items"][0].clone();
    assert_eq!((&it["id"], &it["sketch"]), (&json!(named), &json!(first)), "{it}");
    assert!(close3(&it["position"], [30.0, 40.0, 0.0]), "the first sketch's corner5, not the second's: {it}");
    assert_eq!(s.selection, [Sel::SketchPoint { id: named.clone() }]);

    let measured = s.measure_items(&s.selection);
    assert!(close3(&measured["items"][0]["position"], [30.0, 40.0, 0.0]), "measured selection must be the first sketch's corner5: {measured}");
    let measured_cmd = run(&mut s, "inspect.measure", json!({"items": [it]}));
    assert!(close3(&measured_cmd["items"][0]["position"], [30.0, 40.0, 0.0]), "inspect.measure must be the first sketch's corner5: {measured_cmd}");

    // Re-entering the sketch in place turns its qualified points back into bare ids so selection-driven
    // sketch commands keep resolving them, while another sketch's point stays qualified.
    run(&mut s, "sketch.edit", json!({"sketch": first, "restore_marker": false}));
    assert_eq!(s.selection, [Sel::SketchPoint { id: "corner5".into() }]);

    // A point already naming another sketch stays qualified for that sketch across re-entry and finish.
    run(&mut s, "select.set", json!({"items": [{"type": "sketch_point", "sketch": second, "id": "corner5"}]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.selection, [Sel::SketchPoint { id: format!("{second}:corner5") }]);

    // `sketch.finish_auto_constrain` qualifies bare points of the finished sketch as `sketch.finish` does.
    run(&mut s, "sketch.edit", json!({"sketch": first, "restore_marker": false}));
    run(&mut s, "select.set", json!({"items": [{"type": "sketch_point", "sketch": first, "id": "corner5"}]}));
    assert_eq!(s.selection, [Sel::SketchPoint { id: "corner5".into() }]);
    run(&mut s, "sketch.finish_auto_constrain", json!({}));
    assert_eq!(s.selection, [Sel::SketchPoint { id: named.clone() }]);
    let measured = s.measure_items(&s.selection);
    assert!(close3(&measured["items"][0]["position"], [30.0, 40.0, 0.0]), "{measured}");

    // Implicitly closing an open sketch via another view/edit transition (`finish_open_edits`)
    // when another view is focused also keeps its bare points qualified instead of restoring raw ids.
    run(&mut s, "sketch.edit", json!({"sketch": first, "restore_marker": false}));
    run(&mut s, "select.set", json!({"items": [{"type": "sketch_point", "sketch": first, "id": "corner5"}]}));
    assert_eq!(s.selection, [Sel::SketchPoint { id: "corner5".into() }]);
    let view = s.sketching_view.unwrap_or(1) + 99;
    s.sketching_view = Some(view);
    s.prepare_view_close(view).unwrap();
    assert_eq!(s.selection, [Sel::SketchPoint { id: named }]);
    let measured = s.measure_items(&s.selection);
    assert!(close3(&measured["items"][0]["position"], [30.0, 40.0, 0.0]), "{measured}");
}

/// #18233: Select All takes every shown body; in an open sketch, every curve of the sketch
/// (construction ones too) and its points on no curve, not projected geometry or the origin.
/// It replaces the selection and is no undo step.
#[test]
fn select_all_takes_the_shown_bodies_or_the_open_sketchs_own_geometry() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"body_name": "Spare", "corner": [30, 0, 0], "length": 5, "width": 5, "height": 5}));
    run(&mut s, "solid.box", json!({"body_name": "Stowed", "corner": [60, 0, 0], "length": 5, "width": 5, "height": 5}));
    run(&mut s, "browser.visibility", json!({"items": ["Stowed"], "visible": false}));
    run(&mut s, "select.set", json!({"items": [{"type": "face", "body": "Block", "index": 0}]}));
    let undo = s.undo.len();
    assert_eq!(run(&mut s, "select.all", json!({}))["selected"], 2);
    // An ordinary design gets the list it always got: the shown bodies by name.
    assert_eq!(s.selection, ["Block", "Spare"].map(|name| Sel::Body { name: name.into() }));
    assert!(!s.selection_all_bodies, "below the cap Select All lists the bodies");
    assert_eq!(s.undo.len(), undo, "no undo step");

    // A placed part an Isolate hid (its placement hidden, not its body) is not shown either: it
    // stays out of the list, as it stays out of the whole-body scope.
    run(&mut s, "component.create", json!({"name": "Stored"}));
    run(&mut s, "solid.box", json!({"corner": [90, 0, 0], "length": 5, "width": 5, "height": 5}));
    run(&mut s, "component.activate", json!({"component": 0}));
    assert_eq!(run(&mut s, "select.all", json!({}))["selected"], 3);
    run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "Block"}]}));
    run(&mut s, "browser.isolate", json!({}));
    assert_eq!(run(&mut s, "select.all", json!({}))["selected"], 1);
    assert_eq!(s.selection, [Sel::Body { name: "Block".into() }]);
    select_every_shown_body(&mut s);
    assert_eq!(s.selected_count().unwrap(), 1, "the scope agrees");
    run(&mut s, "browser.unisolate", json!({}));

    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [5, 0, 0], "body": "Block"}]}));
    run(&mut s, "sketch.line", json!({"points": [[20, 20], [40, 20]], "ids": ["rail"], "connect": false}));
    run(&mut s, "sketch.line", json!({"points": [[20, 30], [40, 30]], "ids": ["guide"], "construction": true, "connect": false}));
    run(&mut s, "sketch.point", json!({"point": [50, 50], "id": "pin", "connect": false}));
    let undo = s.undo.len();
    let doc = s.doc.to_json();
    assert_eq!(run(&mut s, "select.all", json!({}))["selected"], 3);
    let mut got: Vec<String> = s.selection.iter().map(|x| format!("{x:?}")).collect();
    got.sort();
    let mut want: Vec<String> = [
        Sel::SketchCurve { id: "guide".into(), sketch: None },
        Sel::SketchCurve { id: "rail".into(), sketch: None },
        Sel::SketchPoint { id: "pin".into() },
    ]
    .iter()
    .map(|x| format!("{x:?}"))
    .collect();
    want.sort();
    assert_eq!(got, want, "the projected edge and the origin stay out");
    assert_eq!((s.doc.to_json(), s.undo.len()), (doc, undo), "selecting edits nothing");
}

/// What Select All does on a design with more shown bodies than `MAX_SELECTION`: the whole-body
/// scope. The tests below take it on small designs, where Select All itself lists the bodies.
fn select_every_shown_body(s: &mut Session) {
    s.clear_selection();
    s.selection_all_bodies = true;
}

#[test]
fn select_all_lists_bodies_up_to_the_cap_and_takes_the_scope_above_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "select.all", json!({}));
    let got = run(&mut s, "selection.get", json!({}));
    assert_eq!(got["count"], json!(1), "{got}");
    assert_eq!(got["items"].as_array().map(Vec::len), Some(1), "the body is listed: {got}");
    assert!(got.get("all_bodies").is_none(), "no scope on an ordinary design: {got}");
    // The cap itself is the line: as many bodies as select.set takes are a list, one more a scope.
    let bodies = |n: usize| (0..n).map(|i| Sel::Body { name: format!("Body{i}") });
    assert_eq!(super::listed_bodies(bodies(super::MAX_SELECTION)).map(|l| l.len()), Some(super::MAX_SELECTION));
    assert_eq!(super::listed_bodies(bodies(super::MAX_SELECTION + 1)), None);
}

#[test]
fn a_whole_body_selection_follows_the_bodies_the_design_shows() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
    select_every_shown_body(&mut s);
    assert_eq!(s.selected_count().unwrap(), 1);
    // A body added later is selected without naming it: the scope resolves against the world.
    run(&mut s, "solid.box", json!({"body_name": "Later", "corner": [30, 0, 0], "length": 5, "width": 5, "height": 5}));
    assert_eq!(s.selected_count().unwrap(), 2);
    assert_eq!(s.selected_items().unwrap().len(), 2);
    // Hiding one takes it out of the scope, as it left the list before.
    run(&mut s, "browser.visibility", json!({"items": ["Later"], "visible": false}));
    assert_eq!(s.selected_count().unwrap(), 1);
    run(&mut s, "select.clear", json!({}));
    assert!(!s.selection_all_bodies, "clearing ends the scope");
    assert!(!s.has_selection());
}

#[test]
fn selecting_one_thing_after_select_all_selects_only_that() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"body_name": "Spare", "corner": [30, 0, 0], "length": 5, "width": 5, "height": 5}));
    select_every_shown_body(&mut s);
    assert!(s.selection_all_bodies);
    run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "Spare"}]}));
    assert!(!s.selection_all_bodies, "a particular pick replaces the scope");
    assert_eq!(s.selection, [Sel::Body { name: "Spare".into() }]);
}

#[test]
fn delete_takes_every_body_of_a_whole_body_selection() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"body_name": "Spare", "corner": [30, 0, 0], "length": 5, "width": 5, "height": 5}));
    select_every_shown_body(&mut s);
    let done = run(&mut s, "selection.delete", json!({"all_bodies": true}));
    assert_eq!(done["bodies"], json!(["Block", "Spare"]), "{done}");
    assert!(s.world_state().unwrap().bodies.is_empty(), "every shown body went");
}

#[test]
fn the_whole_body_selection_reports_its_count_without_listing_bodies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"body_name": "Spare", "corner": [30, 0, 0], "length": 5, "width": 5, "height": 5}));
    select_every_shown_body(&mut s);
    let got = run(&mut s, "selection.get", json!({}));
    assert_eq!(got["count"], json!(2), "{got}");
    assert_eq!(got["all_bodies"], json!(true), "{got}");
    assert_eq!(got["items"], json!([]), "a scope names no items");
}

#[test]
fn a_whole_body_selection_ends_with_undo_and_waits_in_a_sketch() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"body_name": "Spare", "corner": [30, 0, 0], "length": 5, "width": 5, "height": 5}));
    select_every_shown_body(&mut s);
    // Undo clears the selection, the scope with it, as it clears a list.
    run(&mut s, "edit.undo", json!({}));
    assert!(!s.has_selection(), "undo ends the scope");
    assert!(!s.selection_all_bodies);
    select_every_shown_body(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    // In a sketch the bodies are not what Delete or the menus act on.
    assert!(!s.has_selection(), "an open sketch sets the body scope aside");
    assert_eq!(s.selected_items().unwrap(), Vec::<Sel>::new());
}

#[test]
fn adding_to_a_whole_body_selection_keeps_it_and_a_refused_pick_changes_nothing() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"body_name": "Spare", "corner": [30, 0, 0], "length": 5, "width": 5, "height": 5}));
    select_every_shown_body(&mut s);
    // A Shift+click on a shown body adds nothing new: the scope stays, still unlisted.
    let added = run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "Spare"}], "add": true}));
    assert_eq!(added["selected"], 2, "{added}");
    assert!(s.all_bodies_selected() && s.selection.is_empty());
    // Adding something else adds it to the bodies the scope covers.
    run(&mut s, "select.set", json!({"items": [{"type": "plane", "name": "XY"}], "add": true}));
    assert!(!s.selection_all_bodies);
    assert_eq!(
        s.selection,
        [Sel::Body { name: "Block".into() }, Sel::Body { name: "Spare".into() }, Sel::Plane { name: "XY".into(), feature: None }]
    );
    // A select that is refused leaves the selection as it was.
    select_every_shown_body(&mut s);
    assert!(s.execute("select.set", &json!({"items": [{"type": "body", "name": "Missing"}]})).is_err());
    assert!(s.all_bodies_selected(), "a refused select keeps the scope");
}

#[test]
fn inverting_a_whole_body_selection_leaves_nothing_selected() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
    select_every_shown_body(&mut s);
    assert_eq!(run(&mut s, "select.invert", json!({}))["selected"], 0);
    assert!(!s.has_selection() && !s.selection_all_bodies, "every shown body was selected");
}

#[test]
fn delete_of_all_bodies_takes_the_shown_bodies_whatever_is_selected() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"body_name": "Spare", "corner": [30, 0, 0], "length": 5, "width": 5, "height": 5}));
    let first = s.doc.features[0].id;
    // A feature selected now is not what `all_bodies` names.
    run(&mut s, "select.set", json!({"items": [{"type": "feature", "id": first}]}));
    let done = run(&mut s, "selection.delete", json!({"all_bodies": true}));
    assert_eq!(done["bodies"], json!(["Block", "Spare"]), "{done}");
    assert_eq!(s.doc.features.iter().filter(|f| f.id == first).count(), 1, "the selected feature stays");
}

#[test]
fn delete_of_a_whole_body_selection_keeps_locked_bodies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"body_name": "Spare", "corner": [30, 0, 0], "length": 5, "width": 5, "height": 5}));
    s.visibility.locked_bodies.push("Spare".into());
    select_every_shown_body(&mut s);
    let done = run(&mut s, "selection.delete", json!({"all_bodies": true}));
    assert_eq!(done["bodies"], json!(["Block"]), "{done}");
    let left: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(left, ["Spare"], "a locked body stays, as it does when the selection names it");
    assert!(!s.has_selection());
}

#[test]
fn construction_points_report_their_position() {
    let mut s = Session::default();
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [15, 6, 7]}, "name": "Pin"}));
    run(&mut s, "select.set", json!({"items": [{"type": "construction_point", "name": "Pin"}]}));
    let r = run(&mut s, "selection.get", json!({}));
    let it = &r["items"][0];
    assert_eq!(it["kind"], "construction_point", "{it}");
    assert_eq!(it["name"], "Pin", "{it}");
    assert!(close3(&it["position"], [15.0, 6.0, 7.0]), "{it}");
}

#[test]
fn assembly_bodies_report_their_component_and_placement() {
    let mut s = Session::default();
    let created = run(&mut s, "component.create", json!({"name": "Part"}));
    let component = created["component"].as_u64().unwrap();
    let first = created["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 2, "width": 3, "height": 4, "body_name": "Block", "operation": "new"}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first}))["occurrence"].as_u64().unwrap();
    let name = s.occurrence_placement(&[second]).unwrap().bodies[0].world.clone();
    run(&mut s, "select.set", json!({"items": [{"type": "body", "name": name}, {"type": "occurrence", "path": [second]}]}));
    let r = run(&mut s, "selection.get", json!({}));
    let b = &r["items"][0];
    assert_eq!(b["component"]["id"], component, "{b}");
    assert_eq!(b["component"]["name"], "Part", "{b}");
    assert_eq!(b["occurrence_path"], json!([second]), "{b}");
    assert_eq!(b["source_body"], "Block", "{b}");
    let o = &r["items"][1];
    assert_eq!(o["kind"], "occurrence");
    assert_eq!(o["component"]["id"], component, "{o}");
    assert_eq!(o["bodies"], json!([name]), "{o}");
}

#[test]
fn hostile_params_and_stale_selections_never_fail_badly() {
    let mut s = Session::default();
    let body = holed_box(&mut s);
    // `select.set` refuses a body that isn't there (#9737), so `selection.get` never sees one.
    let e = s.execute("select.set", &json!({"items": [{"type": "edge", "body": "nope", "index": 0, "point": [0, 0, 0]}]}));
    assert!(matches!(e, Err(EngineError::BadParams { .. })), "{e:?}");
    // Items that point at nothing still come back, by identity.
    let stale = json!([
        {"type": "face", "body": body, "index": 999_999, "point": [1e300, -1e300, 0]},
        {"type": "edge", "body": body, "index": usize::MAX, "point": [0, 0, 0]},
        {"type": "vertex", "body": body, "point": [0, 0, 0]},
        {"type": "feature", "id": u64::MAX},
        {"type": "sketch_curve", "id": "zz"},
        {"type": "sketch_point", "id": "99999999999999999999999:p"},
        {"type": "sketch_constraint", "id": ""},
        {"type": "profile", "sketch": 12345, "index": 3},
        {"type": "plane", "name": "XY"},
        {"type": "axis", "name": "Q"},
    ]);
    run(&mut s, "select.set", json!({ "items": stale }));
    let r = run(&mut s, "selection.get", json!({}));
    assert_eq!(r["count"], 10, "{r}");
    for v in [json!(1), json!("yes"), json!([true]), json!({"a": 1})] {
        let e = s.execute("selection.get", &json!({ "detail": v })).unwrap_err();
        assert!(matches!(e, EngineError::BadParams { .. }), "{e}");
    }
    for v in [json!(null), json!([]), json!("x"), json!(f64::MAX), json!({"detail": null})] {
        assert!(s.execute("selection.get", &v).is_ok(), "{v}");
    }
}

/// A feature's or a folder's name is 1…128 characters, as the refusal says, not 128 bytes of its
/// UTF-8: a hundred `ł` (200 bytes) is taken, 129 characters are not.
#[test]
fn feature_and_folder_names_count_characters_not_bytes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Base"}));
    let base = s.doc.find_feature("Base").unwrap().id;
    let group = run(&mut s, "timeline.group", json!({"name": "Housing", "features": [base]}))["group"].as_u64().unwrap();
    let long = "ł".repeat(100);
    run(&mut s, "timeline.rename", json!({"feature": base, "name": long}));
    assert_eq!(s.doc.features.iter().find(|f| f.id == base).map(|f| f.name.as_str()), Some(long.as_str()));
    run(&mut s, "timeline.rename_group", json!({"group": group, "name": long}));
    assert_eq!(s.doc.timeline_groups[0].name, long);
    let too_long = "ł".repeat(129);
    for (command, params) in
        [("timeline.rename", json!({"feature": base, "name": too_long})), ("timeline.rename_group", json!({"group": group, "name": too_long}))]
    {
        let error = s.execute(command, &params).unwrap_err().to_string();
        assert!(error.contains("1…128 characters"), "{command}: {error}");
    }
    // A new folder is given such a name too.
    let made = new_folder(&mut s, json!({"name": too_long.chars().skip(1).collect::<String>()}));
    assert_eq!(s.doc.timeline_groups.iter().find(|g| g.id == made).map(|g| g.name.chars().count()), Some(128));
    // A design with such names is saved and opens again.
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).map_err(|e| e.to_string());
    assert_eq!(reopened.map(|d| d.timeline_groups[0].name.clone()), Ok(long));
}

/// #18098: the boundary of a face set from the exact topology. The top of a plate with a square
/// through hole gives its outer square only, the hole's loop with `holes`; the top and a side
/// give the one loop round both; an open tube's free edges are both its rims; a closed solid has
/// none, and a bad call is refused with the selection as it was.
#[test]
fn select_boundary_takes_the_rim_of_a_face_set_and_leaves_its_holes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name":"Plate", "length":20, "width":20, "height":10}));
    run(&mut s, "solid.box", json!({"corner":[5,5,-1], "length":10, "width":10, "height":12, "operation":"cut"}));
    assert!(s.execute("select.boundary", &json!({})).is_err(), "nothing selected");
    run(&mut s, "select.set", json!({"items":[{"type":"face","body":"Plate","point":[2,2,10]}]}));
    let history = (s.undo.len(), s.redo.len());
    let on_top = |p: Vec3| (p.z - 10.0).abs() < 1e-6;
    let outer = |p: Vec3| [p.x, p.y].iter().any(|c| c.abs() < 1e-6 || (c - 20.0).abs() < 1e-6);

    let r = run(&mut s, "select.boundary", json!({}));
    assert_eq!((r["selected"].as_u64(), r["loops"].as_u64(), r["holes_left"].as_u64()), (Some(4), Some(1), Some(1)), "{r}");
    for item in &s.selection {
        let Sel::Edge { body, point, .. } = item else { panic!("{item:?}") };
        assert!(body == "Plate" && on_top(*point) && outer(*point), "{item:?}");
    }
    assert_eq!(history, (s.undo.len(), s.redo.len()), "selecting is not an undo step");

    run(&mut s, "select.set", json!({"items":[{"type":"face","body":"Plate","point":[2,2,10]}]}));
    let top = match s.selection.first() {
        Some(Sel::Face { index, .. }) => *index,
        other => panic!("{other:?}"),
    };
    let r = run(&mut s, "select.boundary", json!({"holes":true}));
    assert_eq!((r["selected"].as_u64(), r["loops"].as_u64(), r["holes_left"].as_u64()), (Some(8), Some(2), Some(0)), "{r}");
    assert!(s.selection.iter().all(|x| matches!(x, Sel::Edge { point, .. } if on_top(*point))), "{:?}", s.selection);

    // The top and the front side: one loop of six round both (their shared edge is inside the set).
    run(&mut s, "select.set", json!({"items":[{"type":"face","body":"Plate","point":[10,0,5]}]}));
    let side = match s.selection.first() {
        Some(Sel::Face { index, .. }) => *index,
        other => panic!("{other:?}"),
    };
    let r = run(&mut s, "select.boundary", json!({"body":"Plate", "faces":[top, side]}));
    assert_eq!((r["selected"].as_u64(), r["loops"].as_u64(), r["holes_left"].as_u64()), (Some(6), Some(1), Some(1)), "{r}");
    assert!(!s.selection.iter().any(|x| matches!(x, Sel::Edge { point, .. } if on_top(*point) && point.y.abs() < 1e-6)), "{:?}", s.selection);

    // `add` keeps what was selected.
    run(&mut s, "select.boundary", json!({"body":"Plate", "faces":[top], "holes":true, "add":true}));
    // The top's eight edges, three of them already in the loop of six.
    assert_eq!(s.selection.len(), 6 + 5, "{:?}", s.selection);

    // An open tube of four walls: its free edges are both rims, on the body or on all its faces.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 0], "p1": [50, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Square", "distance": "10 mm", "name": "Tube", "body_name": "Tube"}));
    run(&mut s, "select.set", json!({"items":[{"type":"body","name":"Tube"}]}));
    let r = run(&mut s, "select.boundary", json!({}));
    assert_eq!((r["selected"].as_u64(), r["loops"].as_u64(), r["body"].as_str()), (Some(8), Some(2), Some("Tube")), "{r}");
    let r = run(&mut s, "select.boundary", json!({"body":"Tube", "faces":[0, 1, 2, 3]}));
    assert_eq!((r["selected"].as_u64(), r["holes_left"].as_u64()), (Some(8), Some(0)), "both rims are kept: {r}");

    let selected = s.selection.clone();
    for params in [
        json!({"body":"Plate"}),
        json!({"faces":[top]}),
        json!({"body":"Missing"}),
        json!({"body":"Plate", "faces":[]}),
        json!({"body":"Plate", "faces":[u64::MAX]}),
        json!({"body":"Plate", "faces":[-1]}),
        json!({"body":"Plate", "faces":[top], "extra":true}),
        json!({"body":"Plate", "holes":"yes"}),
        json!([]),
    ] {
        assert!(s.execute("select.boundary", &params).is_err(), "{params}");
        assert_eq!(s.selection, selected, "{params}");
    }
}

#[cfg(feature = "solidcore")]
/// #18097: one wall of a block with rounded upright edges selects its four walls and four rounds,
/// not the top or bottom they meet at sharp edges; the top runs on into nothing. The picked face
/// keeps its pick point, `add` keeps the rest of the selection, and a bad call is refused with the
/// selection as it was.
#[test]
fn select_tangent_faces_runs_round_rounded_walls_and_stops_at_sharp_edges() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name":"Block", "length":40, "width":20, "height":10}));
    run(&mut s, "solid.fillet", json!({"edges":[[0,0,5],[40,0,5],[40,20,5],[0,20,5]], "radius":3}));
    assert!(s.execute("select.tangent_faces", &json!({})).is_err(), "nothing selected");
    let history = (s.undo.len(), s.redo.len());
    let pick = |s: &mut Session, point: Value| {
        run(s, "select.set", json!({"items":[{"type":"face","body":"Block","point":point}]}));
        match s.selection.first() {
            Some(Sel::Face { index, .. }) => *index,
            other => panic!("{other:?}"),
        }
    };
    let (top, bottom) = (pick(&mut s, json!([20, 10, 10])), pick(&mut s, json!([20, 10, 0])));
    let wall = pick(&mut s, json!([12, 0, 4]));
    let picked = s.selection.clone();

    let r = run(&mut s, "select.tangent_faces", json!({}));
    assert_eq!((r["selected"].as_u64(), r["body"].as_str()), (Some(8), Some("Block")), "{r}");
    let faces: Vec<u64> = r["faces"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
    assert_eq!((faces.len(), faces.first()), (8, Some(&(wall as u64))), "{r}");
    assert!(!faces.contains(&(top as u64)) && !faces.contains(&(bottom as u64)), "{r}");
    assert_eq!(s.selection.len(), 8);
    assert!(s.selection.contains(&picked[0]), "the wall stays as it was picked: {:?}", s.selection);
    assert_eq!(history, (s.undo.len(), s.redo.len()), "selecting is not an undo step");

    // Again changes nothing: the eight are the whole run.
    assert_eq!(run(&mut s, "select.tangent_faces", json!({}))["selected"], 8);

    let r = run(&mut s, "select.tangent_faces", json!({"body":"Block", "faces":[top]}));
    assert_eq!((r["selected"].as_u64(), &r["faces"]), (Some(1), &json!([top])), "sharp edges all round: {r}");
    let r = run(&mut s, "select.tangent_faces", json!({"body":"Block", "faces":[wall], "add":true}));
    assert_eq!(r["selected"], 9, "{r}");

    let selected = s.selection.clone();
    for params in [
        json!({"body":"Block"}),
        json!({"faces":[top]}),
        json!({"body":"Missing", "faces":[0]}),
        json!({"body":"Block", "faces":[]}),
        json!({"body":"Block", "faces":[u64::MAX]}),
        json!({"body":"Block", "faces":[-1]}),
        json!({"body":"Block", "faces":[top], "extra":true}),
        json!({"body":"Block", "faces":[top], "add":"yes"}),
        json!([]),
    ] {
        assert!(s.execute("select.tangent_faces", &params).is_err(), "{params}");
        assert_eq!(s.selection, selected, "{params}");
    }

    // Faces of two bodies are refused, as Select Boundary refuses them.
    run(&mut s, "solid.box", json!({"body_name":"Other", "corner":[60,0,0], "length":5, "width":5, "height":5}));
    run(&mut s, "select.set", json!({"items":[{"type":"face","body":"Block","index":wall},{"type":"face","body":"Other","index":0}]}));
    let selected = s.selection.clone();
    assert!(s.execute("select.tangent_faces", &json!({})).is_err(), "two bodies");
    assert_eq!(s.selection, selected, "a refusal leaves the selection as it was");
}

#[cfg(feature = "solidcore")]
/// #18097: Select Region goes on past shallow creases and stops at harsh ones. A block whose front
/// turns by an angle halfway along: at 30° the two halves are one region, which Select Tangent Faces
/// keeps apart; at 45° (a chamfer's turn) they are two; the square corners always end it.
#[test]
fn select_region_goes_past_shallow_creases_and_stops_at_harsh_ones() {
    for (degrees, region) in [(3.0_f64, 2), (30.0, 2), (45.0, 1)] {
        let mut s = Session::default();
        let rise = 10.0 * cad_geom::det::tan(degrees.to_radians());
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0],[20,rise],[20,32],[0,32]], "closed":true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":5}));
        let front = json!({"items":[{"type":"face","body":"Body1","point":[5,0,2.5]}]});
        run(&mut s, "select.set", front.clone());
        let r = run(&mut s, "select.region", json!({}));
        assert_eq!((r["selected"].as_u64(), r.get("undecided_edges")), (Some(region), None), "{degrees}: {r}");
        run(&mut s, "select.set", front);
        assert_eq!(run(&mut s, "select.tangent_faces", json!({}))["selected"], 1, "{degrees}");
    }
}

#[cfg(feature = "solidcore")]
/// #18097: one inside wall of an open box shelled from a block with rounded edges selects the whole
/// inside, one outside wall the whole outside, and neither the square rim between them: four walls,
/// four upright rounds, the floor and the eight rounds of its edge on each side, and the rim is the
/// one face left.
#[test]
fn select_region_takes_the_inside_or_the_outside_of_a_shell() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name":"Tray", "length":40, "width":30, "height":20}));
    run(&mut s, "solid.fillet", json!({"edges":[[0,0,10],[40,0,10],[40,30,10],[0,30,10]], "radius":6}));
    run(&mut s, "solid.fillet", json!({"edges":[[20,0,0]], "radius":4}));
    run(&mut s, "solid.shell", json!({"body":"Tray", "faces":[[20,15,20]], "thickness":2}));
    let region = |s: &mut Session, point: Value| {
        run(s, "select.set", json!({"items":[{"type":"face","body":"Tray","point":point}]}));
        let r = run(s, "select.region", json!({}));
        assert_eq!(r.get("undecided_edges"), None, "{r}");
        r["faces"].as_array().unwrap().iter().filter_map(Value::as_u64).collect::<std::collections::BTreeSet<u64>>()
    };
    let (inside, outside) = (region(&mut s, json!([20, 2, 12])), region(&mut s, json!([20, 0, 12])));
    let rim = region(&mut s, json!([20, 1, 20]));
    assert_eq!((inside.len(), outside.len(), rim.len()), (17, 17, 1), "{inside:?} {outside:?} {rim:?}");
    let all: std::collections::BTreeSet<u64> = inside.iter().chain(&outside).chain(&rim).copied().collect();
    let count = s.world_state().unwrap().body("Tray").unwrap().body.face_count();
    assert_eq!((all.len(), count), (35, 35), "the three share no face and leave none out");
}

#[cfg(feature = "solidcore")]
/// #18097: two walls that turn by the chain angle itself, where the kernel can't tell whether they
/// are smooth: the run stops there and the reply names the edge. Turned half as much they are one
/// run and turned twice as much they are two, with nothing undecided.
#[test]
fn select_tangent_faces_names_the_edges_it_could_not_decide() {
    let run_from_front = |angle: f64| {
        let mut s = Session::default();
        let rise = 10.0 * cad_geom::det::tan(angle);
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0],[20,rise],[20,12],[0,12]], "closed":true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":5}));
        run(&mut s, "select.set", json!({"items":[{"type":"face","body":"Body1","point":[5,0,2.5]}]}));
        run(&mut s, "select.tangent_faces", json!({}))
    };
    let at = run_from_front(solidcraft_geom::TANGENT_CHAIN);
    assert_eq!((at["selected"].as_u64(), at["undecided_edges"].as_array().map(Vec::len)), (Some(1), Some(1)), "{at}");
    for (turn, selected) in [(0.5, 2), (2.0, 1)] {
        let r = run_from_front(turn * solidcraft_geom::TANGENT_CHAIN);
        assert_eq!((r["selected"].as_u64(), r.get("undecided_edges")), (Some(selected), None), "{turn}: {r}");
    }
}

#[cfg(feature = "solidcore")]
/// #18094: one rim edge of a pocket selects the pocket's rim, the loop of the flat top face that
/// holds the edge, from the exact topology; `face` picks another of the edge's faces, and a call
/// that names no edge, half an edge, a face the edge doesn't bound or an unknown key is refused
/// with the selection as it was. With `add`, an edge already selected is not added again.
#[test]
fn select_edge_loop_takes_the_rim_of_a_pocket_from_one_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name":"Plate", "length":20, "width":20, "height":10}));
    run(&mut s, "solid.box", json!({"corner":[5,5,5], "length":10, "width":10, "height":5, "operation":"cut"}));
    assert!(s.execute("select.edge_loop", &json!({})).is_err(), "nothing selected");
    run(&mut s, "select.set", json!({"items":[{"type":"edge","body":"Plate","point":[10,5,10]}]}));
    let Some(Sel::Edge { index: picked, .. }) = s.selection.first().cloned() else { panic!("{:?}", s.selection) };
    let history = (s.undo.len(), s.redo.len());
    let selected_edges = |s: &Session| {
        let mut out: Vec<usize> = s.selection.iter().filter_map(|x| if let Sel::Edge { index, .. } = x { Some(*index) } else { None }).collect();
        out.sort_unstable();
        out
    };
    let sorted = |r: &Value| {
        let mut out: Vec<usize> = r["edges"].as_array().unwrap().iter().map(|e| e.as_u64().unwrap() as usize).collect();
        out.sort_unstable();
        out
    };

    // The pocket's rim, read from the B-rep record without the command: the plate's top is the
    // face with an inner loop (not its first, outer one) through the picked edge, and the rim is
    // that loop's edges.
    let (expected_top, mut expected_rim) = {
        let state = s.world_state().unwrap();
        let record = state.body("Plate").unwrap().body.record();
        record
            .faces
            .iter()
            .enumerate()
            .find_map(|(f, face)| {
                face.loops.iter().skip(1).find_map(|l| match l {
                    solidcraft_kernel::api::record::brep::Loop::Edges { edges } if edges.iter().any(|u| u.edge as usize == picked) => {
                        Some((f, edges.iter().map(|u| u.edge as usize).collect::<Vec<usize>>()))
                    }
                    _ => None,
                })
            })
            .expect("the picked edge is on the top face's inner loop")
    };
    expected_rim.sort_unstable();
    let r = run(&mut s, "select.edge_loop", json!({}));
    assert_eq!(r["selected"], 4, "{r}");
    let rim = sorted(&r);
    assert_eq!(rim, expected_rim, "by default the loop is the pocket's rim on the top face: {r}");
    assert_eq!(r["face"].as_u64(), Some(expected_top as u64), "{r}");
    assert!(rim.contains(&picked), "{r}");
    assert!(s.selection.iter().all(|x| matches!(x, Sel::Edge { body, .. } if body == "Plate")), "{:?}", s.selection);
    assert_eq!(selected_edges(&s), rim);
    let top = r["face"].as_u64().unwrap() as usize;
    assert_eq!(history, (s.undo.len(), s.redo.len()), "selecting is not an undo step");

    // The pocket wall under the picked edge: its own loop of four, the picked edge the only one
    // it shares with the rim.
    let state = s.world_state().unwrap();
    let record = state.body("Plate").unwrap().body.record();
    let wall = (0..record.faces.len())
        .find(|&f| {
            f != top
                && record.faces[f].loops.iter().any(
                    |l| matches!(l, solidcraft_kernel::api::record::brep::Loop::Edges { edges } if edges.iter().any(|u| u.edge as usize == picked)),
                )
        })
        .unwrap();
    drop(state);
    let r = run(&mut s, "select.edge_loop", json!({"body":"Plate", "edge":picked, "face":wall}));
    assert_eq!((r["face"].as_u64(), r["selected"].as_u64()), (Some(wall as u64), Some(4)), "{r}");
    let around_wall = sorted(&r);
    assert_eq!(selected_edges(&s), around_wall);
    assert_eq!(around_wall.iter().filter(|e| !rim.contains(e)).count(), 3, "{r}");

    // `add` keeps what was selected: the rim's four and the wall's three others.
    run(&mut s, "select.edge_loop", json!({"body":"Plate", "edge":picked, "add":true}));
    assert_eq!(s.selection.len(), 7, "{:?}", s.selection);

    // An edge picked away from its middle and then grown with `add` stays one item, at the point
    // it was picked: the loop adds the other three only.
    let off_middle = Vec3::new(7.0, 5.0, 10.0);
    run(&mut s, "select.set", json!({"items":[{"type":"edge","body":"Plate","point":off_middle}]}));
    run(&mut s, "select.edge_loop", json!({"add":true}));
    assert_eq!(selected_edges(&s), rim, "{:?}", s.selection);
    assert!(s.selection.contains(&Sel::Edge { body: "Plate".into(), index: picked, point: off_middle }), "{:?}", s.selection);

    let selected = s.selection.clone();
    for params in [
        json!({"body":"Plate"}),
        json!({"edge":picked}),
        json!({"body":"Missing", "edge":0}),
        json!({"body":"Plate", "edge":u64::MAX}),
        json!({"body":"Plate", "edge":-1}),
        json!({"body":"Plate", "edge":picked, "face":u64::MAX}),
        json!({"body":"Plate", "edge":picked, "face":(0..20).find(|f| *f != top && *f != wall).unwrap()}),
        json!({"body":"Plate", "edge":picked, "extra":true}),
        json!([]),
    ] {
        assert!(s.execute("select.edge_loop", &params).is_err(), "{params}");
        assert_eq!(s.selection, selected, "{params}");
    }
}

#[cfg(feature = "solidcore")]
/// #18126: one free edge of an open tube of four walls selects the rim it is on, which Patch then
/// closes flat; `face` still gives the loop round the wall, and an edge between two walls does too.
#[test]
fn select_edge_loop_takes_the_open_rim_of_a_sheet() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Square", "distance": "15 mm", "body_name": "Tube"}));
    let heights = |s: &Session| {
        let mut out: Vec<f64> = s.selection.iter().filter_map(|x| if let Sel::Edge { point, .. } = x { Some(point.z) } else { None }).collect();
        out.sort_by(f64::total_cmp);
        out
    };
    for z in [15.0, 0.0] {
        run(&mut s, "select.set", json!({"items":[{"type":"edge","body":"Tube","point":[10,0,z]}]}));
        let r = run(&mut s, "select.edge_loop", json!({}));
        assert_eq!(r["selected"], json!(4), "{r}");
        assert!(heights(&s).iter().all(|h| (h - z).abs() < 1e-9), "the rim at {z}: {:?}", s.selection);
        run(&mut s, "select.set", json!({"items":[{"type":"edge","body":"Tube","point":[10,0,z]}]}));
        let round_the_wall = run(&mut s, "select.edge_loop", json!({"face": r["face"]}));
        assert_eq!(round_the_wall["selected"], json!(4), "{round_the_wall}");
        assert!(heights(&s).iter().any(|h| (h - 7.5).abs() < 1e-9), "an upright too: {:?}", s.selection);
    }
    run(&mut s, "select.set", json!({"items":[{"type":"edge","body":"Tube","point":[0,0,7.5]}]}));
    run(&mut s, "select.edge_loop", json!({}));
    assert_eq!(heights(&s), [0.0, 7.5, 7.5, 15.0], "an edge between two walls keeps to a wall");

    run(&mut s, "select.set", json!({"items":[{"type":"edge","body":"Tube","point":[10,0,15]}]}));
    run(&mut s, "select.edge_loop", json!({}));
    let rim: Vec<Value> =
        s.selection.iter().filter_map(|x| if let Sel::Edge { point, .. } = x { Some(json!([point.x, point.y, point.z])) } else { None }).collect();
    run(&mut s, "surface.patch", json!({"edges": rim, "body": "Tube", "body_name": "Lid"}));
    let area = run(&mut s, "inspect.measure", json!({"body": "Lid"}));
    assert!((area["bodies"][0]["area_mm2"].as_f64().unwrap_or_default() - 200.0).abs() < 1e-6, "{area}");
}

/// #18098 (review): a hole is told from the faces' loops, not from boxes, so a square face that
/// sits in the box of an L-shaped face, but outside the face, keeps its edges; two loops that only
/// meet at a vertex are two loops; and `add` keeps an edge the user picked as it was picked.
#[test]
fn select_boundary_tells_holes_by_topology_and_walks_each_loop() {
    // An L-shaped top at z = 2 round a pocket, and a 1 × 1 boss in the pocket up to z = 2.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name":"Part", "length":10, "width":10, "height":2}));
    run(&mut s, "solid.box", json!({"corner":[2,2,1], "length":8, "width":8, "height":2, "operation":"cut"}));
    run(&mut s, "solid.box", json!({"corner":[4,4,1], "length":1, "width":1, "height":1, "operation":"join"}));
    let faces =
        |s: &Session| s.selection.iter().filter_map(|x| if let Sel::Face { index, .. } = x { Some(*index) } else { None }).collect::<Vec<_>>();
    run(&mut s, "select.set", json!({"items":[{"type":"face","body":"Part","point":[1,1,2]}, {"type":"face","body":"Part","point":[4.5,4.5,2]}]}));
    let both = faces(&s);
    assert_eq!(both.len(), 2, "{:?}", s.selection);
    let r = run(&mut s, "select.boundary", json!({}));
    assert_eq!((r["selected"].as_u64(), r["loops"].as_u64(), r["holes_left"].as_u64()), (Some(10), Some(2), Some(0)), "{r}");

    // A user's pick on the L's edge at y = 0 stays as it was picked when the L's loop is added.
    run(&mut s, "select.set", json!({"items":[{"type":"edge","body":"Part","point":[3,0,2]}]}));
    let picked = s.selection.clone();
    let r = run(&mut s, "select.boundary", json!({"body":"Part", "faces":[both[0]], "add":true}));
    assert_eq!((r["selected"].as_u64(), r["edges"].as_array().map(Vec::len)), (Some(6), Some(6)), "{r}");
    assert!(picked.iter().all(|p| s.selection.contains(p)), "{:?}", s.selection);

    // A top split into four quadrants: two opposite quadrants meet only at the centre.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name":"Quad", "length":10, "width":10, "height":1}));
    run(&mut s, "solid.split_face", json!({"faces":[[2,2,1]], "plane":{"origin":[5,0,0], "normal":[1,0,0]}}));
    run(&mut s, "solid.split_face", json!({"faces":[[2,2,1], [8,2,1]], "plane":{"origin":[0,5,0], "normal":[0,1,0]}}));
    run(&mut s, "select.set", json!({"items":[{"type":"face","body":"Quad","point":[2,2,1]}, {"type":"face","body":"Quad","point":[8,8,1]}]}));
    assert_eq!(faces(&s).len(), 2, "{:?}", s.selection);
    let r = run(&mut s, "select.boundary", json!({}));
    assert_eq!((r["selected"].as_u64(), r["loops"].as_u64(), r["holes_left"].as_u64()), (Some(8), Some(2), Some(0)), "{r}");
}

/// #19632: `solid.hole` takes length expressions as `position`, but the stored hole keeps them in
/// `at` and `position` is the evaluated point, so editing `position` with an expression failed
/// with "expected f64". The edit takes it as the creation command does and the hole follows it.
#[test]
fn a_hole_position_edited_with_an_expression_follows_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "p", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": ["p", "20", "10"], "diameter": "6 mm", "name": "H"}));
    let reply = run(&mut s, "timeline.edit", json!({"feature": "H", "set": {"position": ["p + 10 mm", "20", "10"]}}));
    assert_eq!(reply["recomputed"].as_u64(), Some(1), "{reply}");
    let hole = serde_json::to_value(s.doc.find_feature("H").unwrap()).unwrap();
    assert_eq!(hole["at"][0], "p + 10 mm", "the expression is stored in `at`: {hole}");
    assert_eq!(hole["position"][0], 20.0, "`position` keeps the point the hole was made at: {hole}");
    let id = s.doc.find_feature("H").unwrap().id;
    assert_eq!(s.model.result(id).and_then(|r| r.error.clone()), None, "the hole rebuilds");
}

/// A hole placed by a parameter is drilled where the parameter puts it now, but its stored
/// `position` keeps the point it was made at, so `timeline.inspect` showed only that point and a
/// reader of it was off by the parameter's change. The reply also gives `position_now`; the same
/// for a Single hole at a sketch point that has moved. A hole at its given point has none.
#[test]
fn inspecting_a_hole_placed_by_a_parameter_gives_where_it_is_now() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "Y", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": ["30", "Y", "10"], "diameter": "6 mm", "depth": "5 mm", "name": "H"}));
    run(&mut s, "parameters.change", json!({"name": "Y", "expression": "10 mm"}));
    let id = s.doc.find_feature("H").unwrap().id;
    assert_eq!(s.model.result(id).and_then(|r| r.error.clone()), None, "the hole rebuilds");
    let inspected = run(&mut s, "timeline.inspect", json!({"feature": "H"}));
    assert_eq!(inspected["position_now"], json!([30.0, 10.0, 10.0]), "where Y = 10 mm puts the hole: {inspected}");
    assert_eq!(inspected["definition"]["position"], json!([30.0, 40.0, 10.0]), "`position` keeps the point it was made at: {inspected}");
    assert_eq!(inspected["definition"]["at"][1], "Y", "{inspected}");

    // A Single hole at a sketch point follows the point.
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Spot"}));
    run(&mut s, "sketch.point", json!({"point": [70, 20], "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Spot", "points": ["c"], "single": true, "diameter": 4, "depth": 3, "name": "One"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Spot"}));
    run(&mut s, "sketch.move_point", json!({"point": "c", "to": [80, 45]}));
    run(&mut s, "sketch.finish", json!({}));
    let inspected = run(&mut s, "timeline.inspect", json!({"feature": "One"}));
    assert_eq!(inspected["position_now"], json!([80.0, 45.0, 10.0]), "where the sketch point is now: {inspected}");

    // A hole at its given point, and any other feature, have no `position_now`.
    run(&mut s, "solid.hole", json!({"position": [15, 15, 10], "diameter": 4, "depth": 3, "name": "Plain"}));
    for feature in ["Plain", "Spot"] {
        let inspected = run(&mut s, "timeline.inspect", json!({"feature": feature}));
        assert!(inspected.get("position_now").is_none(), "{feature}: {inspected}");
    }
}

#[test]
fn inspecting_a_hole_placed_by_a_driven_dimension_drops_position_now_when_its_sketch_fails() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 10, "name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [0, 30, 0], "length": 40, "width": 20, "height": 10, "operation": "new", "name": "GaugeBlock"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 40, 10]}, "project_edges": false, "name": "Guide"}));
    run(&mut s, "sketch.line", json!({"points": [[5, 5], [25, 5]]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "driven": true, "name": "measured"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"position": ["measured / 2", "10 mm", "10 mm"], "diameter": "4 mm", "depth": "5 mm", "name": "H"}));

    let before = run(&mut s, "timeline.inspect", json!({"feature": "H"}));
    assert_eq!(before["position_now"], json!([10.0, 10.0, 10.0]), "{before}");

    // Suppressing GaugeBlock upstream fails Guide so `measured` is no longer solved.
    run(&mut s, "timeline.suppress", json!({"feature": "GaugeBlock", "suppressed": true}));
    let guide_id = s.doc.find_feature("Guide").unwrap().id;
    assert!(s.model.result(guide_id).and_then(|r| r.error.as_ref()).is_some(), "Guide must fail when its support face is suppressed");
    let after = run(&mut s, "timeline.inspect", json!({"feature": "H"}));
    assert!(after.get("position_now").is_none(), "stale driven value must not produce position_now: {after}");
    assert!(after.get("error").and_then(|v| v.as_str()).is_some_and(|e| !e.is_empty()), "{after}");
}

/// #11258: a feature name belongs to the component that holds it. Two components may hold
/// features with the same name, and a name already taken inside the same component is still
/// refused.
#[test]
fn two_components_may_hold_features_with_the_same_name() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Left"}));
    let left = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Mid"}))["feature"].as_u64().unwrap();
    run(&mut s, "component.create", json!({"name": "Right", "parent": 0}));
    let right = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Mid"}))["feature"].as_u64().unwrap();
    assert_ne!(s.doc.feature(left).unwrap().component, s.doc.feature(right).unwrap().component, "the two planes are in two components");
    assert_eq!(s.doc.feature(left).unwrap().name, "Mid");
    assert_eq!(s.doc.feature(right).unwrap().name, "Mid");
    // A name another component holds is free in this one: a rename takes it.
    let other = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 30, "name": "Upper"}))["feature"].as_u64().unwrap();
    assert_eq!(s.doc.feature(other).unwrap().component, s.doc.feature(right).unwrap().component);
    run(&mut s, "timeline.rename", json!({"feature": other, "name": "Left's plane"}));
    assert_eq!(s.doc.feature(other).unwrap().name, "Left's plane");
    // A name the same component holds is still refused.
    let error = s.execute("timeline.rename", &json!({"feature": other, "name": "Mid"})).unwrap_err().to_string();
    assert!(error.contains("another feature is called `Mid`"), "{error}");
    assert_eq!(s.doc.feature(other).unwrap().name, "Left's plane");
    // From the design root, which holds neither, the shared name is refused with both ids.
    let right_component = s.doc.feature(right).unwrap().component;
    run(&mut s, "component.activate", json!({"component": 0}));
    let error = s.execute("timeline.rename", &json!({"feature": "Mid", "name": "Middle"})).unwrap_err().to_string();
    assert!(error.contains(&format!("the features {left}, {right} have that name")), "{error}");
    run(&mut s, "component.activate", json!({"component": right_component}));
    // The name finds the feature of the component that asks for it.
    run(&mut s, "timeline.rename", json!({"feature": "Mid", "name": "Middle"}));
    assert_eq!(s.doc.feature(right).unwrap().name, "Middle", "the plane of the active component is renamed");
    assert_eq!(s.doc.feature(left).unwrap().name, "Mid", "the plane of the other component keeps its name");
}

/// #11258 for sketches: a command given a sketch's name takes the active component's own sketch,
/// as a plane's name does, never the first sketch of that name in the timeline. From a component
/// that holds neither, a name two sketches share is refused with their ids.
#[test]
fn a_sketch_name_finds_the_sketch_of_the_component_that_asks() {
    let mut s = Session::default();
    let profile = |s: &mut Session, size: f64| {
        let sketch = run(s, "sketch.create", json!({"plane": "XY", "name": "Profile"}))["sketch"].as_u64().unwrap();
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [size, size]}));
        run(s, "sketch.finish", json!({}));
        sketch
    };
    run(&mut s, "component.create", json!({"name": "Left"}));
    let left = profile(&mut s, 10.0);
    run(&mut s, "component.create", json!({"name": "Right", "parent": 0}));
    let right = profile(&mut s, 20.0);
    let right_component = s.doc.feature(right).unwrap().component;
    assert_ne!(s.doc.feature(left).unwrap().component, right_component, "the two sketches are in two components");
    let sketch_of = |s: &Session, id: u64| match &s.doc.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::Extrude { sketch, .. } => sketch.0,
        other => panic!("not an extrude: {other:?}"),
    };
    let extrude = run(&mut s, "solid.extrude", json!({"sketch": "Profile", "distance": 5}))["feature"].as_u64().unwrap();
    assert_eq!(sketch_of(&s, extrude), right, "the active component's own sketch is extruded, not the first `Profile`");
    // The same name opens the same sketch for editing.
    run(&mut s, "sketch.edit", json!({"sketch": "Profile"}));
    assert_eq!(s.active_sketch, Some(right), "the active component's own sketch is opened");
    run(&mut s, "sketch.finish", json!({}));
    // From the design root, which holds neither sketch, the shared name is refused with both ids.
    run(&mut s, "component.activate", json!({"component": 0}));
    let features = s.doc.features.len();
    for (cmd, p) in [("solid.extrude", json!({"sketch": "Profile", "distance": 5})), ("sketch.edit", json!({"sketch": "Profile"}))] {
        let error = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(error.contains(&format!("several sketches are called `Profile` (ids {left}, {right})")), "{cmd}: {error}");
    }
    assert_eq!(s.doc.features.len(), features, "nothing was added");
    // An id still reaches either sketch.
    let extrude = run(&mut s, "solid.extrude", json!({"sketch": left, "distance": 5}))["feature"].as_u64().unwrap();
    assert_eq!(sketch_of(&s, extrude), left);
}

/// `select.mode` (#4255) names every selection mode and gives it back; anything else is refused.
/// A window setting: the design, its history and the selection are untouched.
#[test]
fn select_mode_takes_each_mode_and_leaves_the_design_alone() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "Body1"}]}));
    let (doc, undo, selection) = (s.doc.to_json(), s.undo.len(), s.selection.clone());
    for mode in crate::PickMode::ALL {
        let name = serde_json::to_value(mode).unwrap();
        assert_eq!(run(&mut s, "select.mode", json!({"mode": name})), json!({"mode": name}));
    }
    for p in [json!({}), json!({"mode": "edges"}), json!({"mode": 1}), json!({"mode": null}), json!({"mode": "Bodies"})] {
        assert!(s.execute("select.mode", &p).is_err(), "{p}");
    }
    assert_eq!((s.doc.to_json(), s.undo.len(), s.selection.clone()), (doc, undo, selection));
}

/// A body's faces, edges, vertices and volume, as Remove History must keep them.
fn body_shape(s: &Session, body: &str) -> (usize, usize, usize, f64) {
    let state = s.model.state();
    let b = state.body(body).unwrap_or_else(|| panic!("no body {body}"));
    let volume = solidcraft_kernel::measure(&b.body).unwrap().volume;
    (b.body.face_count(), b.body.edge_count(), b.body.vertex_count(), volume)
}

fn same_body_shape(a: (usize, usize, usize, f64), b: (usize, usize, usize, f64)) {
    assert_eq!((a.0, a.1, a.2), (b.0, b.1, b.2), "faces, edges and vertices");
    assert!((a.3 - b.3).abs() <= 1e-6 * a.3.abs().max(1.0), "volume {} -> {}", a.3, b.3);
}

/// Remove History (#18698): a body built by several features becomes one base feature holding the
/// same B-rep; undo brings the history back and redo takes it away again.
#[test]
fn remove_history_freezes_a_body_built_by_several_features_and_undoes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10, "name": "Base Box"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 20, "operation": "join", "name": "Tower"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 5, 10]], "radius": 1, "name": "Round"}));
    // A 10 mm cube with a 5 x 5 x 10 tower on it, less the fillet's corner along one 10 mm edge.
    let corner = (1.0 - std::f64::consts::PI / 4.0) * 10.0;
    let before = body_shape(&s, "Block");
    assert!((before.3 - (1250.0 - corner)).abs() < 1e-6, "{before:?}");
    let history = s.doc.features.clone();

    let out = run(&mut s, "body.remove_history", json!({"body": "Block"}));
    assert_eq!(out["removed"], json!(["Base Box", "Tower", "Round"]), "{out}");
    assert_eq!(out["kept"], json!([]), "{out}");
    assert_eq!(out["broken"], json!([]), "{out}");
    assert!(out.get("remove").is_none(), "nothing kept builds the body: no Remove feature: {out}");
    assert_eq!(feature_names(&s), ["Block Base"]);
    assert!(matches!(s.doc.features[0].kind, solidcraft_doc::FeatureKind::Import { .. }));
    same_body_shape(before, body_shape(&s, "Block"));
    assert_eq!(out["faces"], before.0);
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    // Edited directly afterwards, as an imported body is.
    run(&mut s, "solid.fillet", json!({"edges": [[0, 5, 0]], "radius": 1, "body": "Block"}));
    assert!(body_shape(&s, "Block").3 < before.3);
    run(&mut s, "edit.undo", json!({}));

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.features, history, "one undo step brings the history back");
    same_body_shape(before, body_shape(&s, "Block"));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(feature_names(&s), ["Block Base"]);
    same_body_shape(before, body_shape(&s, "Block"));

    // Nothing left to remove, and bad bodies, are refused without changing the design.
    let doc = s.doc.clone();
    for p in [json!({"body": "Block"}), json!({"body": "Nope"}), json!({"body": ""}), json!({}), json!({"body": 3})] {
        assert!(s.execute("body.remove_history", &p).is_err(), "{p}");
        assert_eq!(s.doc, doc, "{p}");
    }
}

/// A feature that also builds another body stays, with this body's features before it, and the
/// other body keeps its history and its shape; the base replaces the body after a Remove.
#[test]
fn remove_history_keeps_a_feature_another_body_shares() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "A", "length": 10, "width": 10, "height": 10, "name": "Box A"}));
    run(
        &mut s,
        "solid.box",
        json!({"body_name": "B", "corner": [30, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body", "name": "Box B"}),
    );
    run(&mut s, "solid.move", json!({"bodies": ["A", "B"], "translate": [0, 0, 5], "name": "Lift"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 5, 15]], "radius": 2, "body": "A", "name": "Round A"}));
    let (a, b) = (body_shape(&s, "A"), body_shape(&s, "B"));

    let out = run(&mut s, "body.remove_history", json!({"body": "A"}));
    assert_eq!(out["removed"], json!(["Round A"]), "{out}");
    assert_eq!(out["kept"], json!(["Box A", "Lift"]), "{out}");
    assert_eq!(out["broken"], json!([]), "{out}");
    let remove = out["remove"].as_str().unwrap().to_string();
    assert_eq!(feature_names(&s), ["Box A", "Box B", "Lift", "Remove A", "A Base"]);
    assert_eq!(remove, "Remove A");
    same_body_shape(a, body_shape(&s, "A"));
    same_body_shape(b, body_shape(&s, "B"));
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    // One undo step brings A's fillet back.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(feature_names(&s), ["Box A", "Box B", "Lift", "Round A"]);
    run(&mut s, "edit.redo", json!({}));

    // With the last feature that built A also moving B, nothing of A's can go: refused, unchanged.
    let mut t = Session::default();
    run(&mut t, "solid.box", json!({"body_name": "A", "length": 10, "width": 10, "height": 10}));
    run(&mut t, "solid.box", json!({"body_name": "B", "corner": [30, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body"}));
    run(&mut t, "solid.move", json!({"bodies": ["A", "B"], "translate": [0, 0, 5]}));
    let doc = t.doc.clone();
    let err = t.execute("body.remove_history", &json!({"body": "A"})).unwrap_err().to_string();
    assert!(err.contains("nothing to remove"), "{err}");
    assert_eq!(t.doc, doc);
}

/// #30886: after Remove History keeps a feature that also cuts another body, the timeline has two
/// bodies named `Block` in turn: the kept features' one, which `Remove Block` takes away, and the
/// base feature's. Renaming the base feature's body renames it alone: the kept features and the
/// Remove still act on the earlier body, and the design keeps its two bodies and their shapes.
#[test]
fn renaming_the_body_remove_history_left_keeps_the_earlier_bodys_references() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 40, "corner": [-50, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [60, 20, 10], "operation": "new", "body_name": "Other"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 5, "height": 200, "base": [-70, 30, 20], "axis": "X", "operation": "cut", "targets": ["Block", "Other"], "name": "Cross bore"}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 5, "height": 40, "base": [0, 30, 0], "axis": "Z", "operation": "cut", "targets": ["Block"], "name": "Block bore"}),
    );
    let out = run(&mut s, "body.remove_history", json!({"body": "Block"}));
    assert_eq!(out["kept"], json!(["Box1", "Cross bore"]), "{out}");
    assert_eq!(out["remove"], json!("Remove Block"), "{out}");
    let (block, other) = (body_shape(&s, "Block"), body_shape(&s, "Other"));
    // The box less two bores of radius 5 (200 mm across 100 mm of it, 40 mm through it, crossing
    // inside): 229,671.09 mm³; the cube less its 20 mm of the cross bore: 6,429.20 mm³.
    assert!((block.3 - 229_671.092_4).abs() < 1e-3, "{block:?}");
    assert!((other.3 - 6_429.203_7).abs() < 1e-3, "{other:?}");
    let history = s.doc.features.clone();

    run(&mut s, "body.rename", json!({"body": "Block", "name": "Part"}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let mut names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    names.sort();
    assert_eq!(names, ["Other", "Part"]);
    same_body_shape(block, body_shape(&s, "Part"));
    same_body_shape(other, body_shape(&s, "Other"));
    // The features before the base feature still name the earlier body.
    for name in ["Cross bore", "Remove Block"] {
        let f = s.doc.features.iter().find(|f| f.name == name).unwrap();
        let json = serde_json::to_string(f).unwrap();
        assert!(json.contains("\"Block\"") && !json.contains("\"Part\""), "{name}: {json}");
    }
    let mut fresh = Session::new((*s.doc).clone());
    fresh.refresh();
    assert!(fresh.model.results.iter().all(|r| r.error.is_none()), "after a full evaluation");
    same_body_shape(block, body_shape(&fresh, "Part"));
    same_body_shape(other, body_shape(&fresh, "Other"));

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.features, history, "one undo step");
}

/// The base feature's B-rep is saved inside the design as a binary part, not text in its JSON,
/// and reopens as the same body with references to its faces still found.
#[test]
fn remove_history_saves_and_reopens_the_same_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 5, 10]], "radius": 1}));
    run(&mut s, "solid.box", json!({"body_name": "Other", "corner": [30, 0, 0], "length": 4, "width": 4, "height": 4, "operation": "new_body"}));
    let before = body_shape(&s, "Block");
    run(&mut s, "body.remove_history", json!({"body": "Block"}));
    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let parts: Vec<String> = archive.file_names().map(|name| name.unwrap().to_string()).collect();
    assert!(parts.iter().any(|n| n.starts_with("blobs/") && n.ends_with(".records")), "{parts:?}");
    let mut reopened = Session::new(solidcraft_io::read_design(&bytes).unwrap());
    reopened.refresh();
    same_body_shape(before, body_shape(&reopened, "Block"));
    assert_eq!(feature_names(&reopened), feature_names(&s));
    assert!(reopened.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()));
}

/// A cut splits a block in two; Remove History on the split-off piece keeps the cut (it also
/// builds the block) and adds a Remove feature for the piece the cut made. Remove History on the
/// block then takes the cut away: the piece it made is never built, so that Remove feature goes
/// with it instead of failing from then on (`unknown body`), and both bodies stay as they were,
/// also when the design is opened again.
#[test]
fn remove_history_folds_a_remove_whose_body_only_the_removed_features_made() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "length": 60, "width": 20, "height": 10}));
    run(&mut s, "solid.fillet", json!({"edges": [[60, 10, 10]], "radius": 2}));
    run(&mut s, "solid.box", json!({"corner": [28, -5, -5], "length": 4, "width": 30, "height": 20, "operation": "cut", "name": "Split"}));
    let piece = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| n != "Block").expect("the cut splits off a piece");
    // The block keeps its name on the larger piece (#29302): x 0 to 28, 5,600 mm³; the rounded
    // end, x 32 to 60, is the piece the cut made.
    run(&mut s, "solid.fillet", json!({"edges": [[45, 0, 10]], "radius": 1, "body": piece}));
    let out = run(&mut s, "body.remove_history", json!({"body": piece}));
    assert_eq!(out["kept"], json!(["Split"]), "{out}");
    let remove = out["remove"].as_str().expect("a Remove feature for the piece the cut made").to_string();
    run(&mut s, "solid.fillet", json!({"edges": [[14, 0, 10]], "radius": 1, "body": "Block"}));
    let (block, kept_piece) = (body_shape(&s, "Block"), body_shape(&s, &piece));

    let out = run(&mut s, "body.remove_history", json!({"body": "Block"}));
    assert_eq!(out["broken"], json!([]), "nothing is left failing: {out}");
    let removed: Vec<&str> = out["removed"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(removed.contains(&"Split") && removed.contains(&remove.as_str()), "{out}");
    assert!(s.doc.find_feature(&remove).is_none());
    let failing: Vec<_> = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.clone()).collect();
    assert!(failing.is_empty(), "{failing:?}");
    same_body_shape(block, body_shape(&s, "Block"));
    same_body_shape(kept_piece, body_shape(&s, &piece));

    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let mut reopened = Session::new(solidcraft_io::read_design(&bytes).unwrap());
    reopened.refresh();
    same_body_shape(block, body_shape(&reopened, "Block"));
    same_body_shape(kept_piece, body_shape(&reopened, &piece));
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));

    // Undo brings the cut and the Remove feature back as they were.
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.find_feature(&remove).is_some() && s.doc.find_feature("Split").is_some());
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
}

/// Direct modeling by removing the history again and again: each time the design is saved and
/// opened again with nothing kept but its file (no model cache), every body comes back as the
/// session had it, exactly (vertices and faces within tolerance), and no feature fails. A
/// removed-history body is stored data: replaying it gives the same body every time.
#[test]
fn remove_history_again_and_again_reopens_the_same_body_every_time() {
    fn reopened(s: &Session) -> Session {
        let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
        let mut reopened = Session::new(solidcraft_io::read_design(&bytes).unwrap());
        reopened.refresh();
        reopened
    }
    fn same_as(s: &Session, reopened: &Session, when: &str) {
        let (a, b) = (s.model.state(), reopened.model.state());
        assert_eq!(a.bodies.len(), b.bodies.len(), "{when}");
        for body in &a.bodies {
            let differs = crate::cmd::open_saved_model::difference(body, b.body(&body.name));
            assert!(differs.is_none(), "{when}: {} {differs:?}", body.name);
        }
        let failing: Vec<_> = reopened.model.results.iter().filter(|r| r.error.is_some()).map(|r| (r.name.clone(), r.error.clone())).collect();
        assert!(failing.is_empty(), "{when}: {failing:?}");
    }
    let mut s = Session::default();
    let cycles: [&[(&str, Value)]; 4] = [
        &[
            ("solid.box", json!({"body_name": "Block", "length": 60, "width": 40, "height": 20})),
            ("solid.cylinder", json!({"radius": 5, "height": 40, "base": [15, 20, -10], "operation": "cut"})),
            ("solid.fillet", json!({"edges": [[60, 0, 10]], "radius": 5})),
        ],
        &[
            ("solid.hole", json!({"position": [45, 20, 20], "diameter": 6, "depth": 10})),
            ("solid.press_pull", json!({"face": [30, 30, 20], "distance": 3})),
            ("solid.box", json!({"corner": [30, 0, 23], "length": 10, "width": 10, "height": 8, "operation": "join"})),
            ("solid.fillet", json!({"edges": [[35, 10, 31]], "radius": 1})),
        ],
        &[
            ("solid.offset_face", json!({"faces": [[15, 25, 10]], "distance": -1})),
            ("solid.transform_face", json!({"face": [0, 20, 10], "translate": [-4, 0, 0]})),
        ],
        &[("solid.chamfer", json!({"edges": [[30, 40, 0]], "distance": 2})), ("solid.shell", json!({"faces": [[30, 20, 0]], "thickness": 2}))],
    ];
    for (k, cycle) in cycles.iter().enumerate() {
        for (command, params) in cycle.iter() {
            run(&mut s, command, params.clone());
        }
        let before = body_shape(&s, "Block");
        let out = run(&mut s, "body.remove_history", json!({"body": "Block"}));
        assert_eq!(out["broken"], json!([]), "cycle {k}: {out}");
        same_body_shape(before, body_shape(&s, "Block"));
        let once = reopened(&s);
        same_as(&s, &once, &format!("cycle {k}, reopened"));
        // Opened again from what the reopened design saves: still the same.
        same_as(&s, &reopened(&once), &format!("cycle {k}, reopened twice"));
    }
    // Edits after the last removal replay too.
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 6, "base": [50, 30, 23], "operation": "join"}));
    same_as(&s, &reopened(&s), "after the last removal");
}

/// A design saved in an older format still opens, and Remove History works on it.
#[test]
fn remove_history_on_an_older_format_design() {
    let bytes = include_bytes!("../tests/fixtures/cubeish-chamfer-too-large.sc");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes[..])).unwrap();
    let mut saved = String::new();
    std::io::Read::read_to_string(&mut archive.by_name("document.json").unwrap(), &mut saved).unwrap();
    assert!(saved.contains("\"format\":\"solidcraft/19\""), "the fixture is a format-19 design");
    let doc = solidcraft_io::read_design(bytes).unwrap();
    let mut s = Session::new(doc);
    s.refresh();
    let failing_before: Vec<String> = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.clone()).collect();
    let body = s.model.state().bodies.first().map(|b| b.name.clone()).expect("a body");
    let before = body_shape(&s, &body);
    let out = run(&mut s, "body.remove_history", json!({"body": body}));
    assert_eq!(out["broken"], json!([]), "{out}");
    same_body_shape(before, body_shape(&s, &body));
    let failing_after: Vec<String> = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.clone()).collect();
    assert!(failing_after.iter().all(|f| failing_before.contains(f)), "{failing_before:?} -> {failing_after:?}");
}

/// A sketch on the body's face that builds another body stays, and still finds its face on the
/// base feature; a face's appearance moves to the same face.
#[test]
fn remove_history_keeps_references_to_the_body_faces() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 5, 0]], "radius": 1, "name": "Round"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [5, 5, 10]}, "name": "On Top"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [4, 4]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"profiles": [{"point": [3, 3]}], "distance": 5, "operation": "new_body", "body_name": "Peg", "name": "Peg Pad"}),
    );
    run(&mut s, "appearance.assign", json!({"faces": [[5, 5, 10]], "color": "#ff0000"}));
    let (block, peg) = (body_shape(&s, "Block"), body_shape(&s, "Peg"));
    assert!((peg.3 - 20.0).abs() < 1e-6, "{peg:?}");
    let sketch_before = serde_json::to_value(s.doc.find_feature("On Top").unwrap()).unwrap();

    let out = run(&mut s, "body.remove_history", json!({"body": "Block"}));
    assert_eq!(out["broken"], json!([]), "{out}");
    assert_eq!(out["removed"].as_array().map(Vec::len), Some(2), "the box and the fillet: {out}");
    assert_eq!(out["removed"][1], "Round", "{out}");
    assert!(s.doc.find_feature("On Top").is_some() && s.doc.find_feature("Peg Pad").is_some(), "Peg's features stay");
    assert_ne!(serde_json::to_value(s.doc.find_feature("On Top").unwrap()).unwrap(), sketch_before, "the sketch's face moved to the base");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>());
    same_body_shape(block, body_shape(&s, "Block"));
    same_body_shape(peg, body_shape(&s, "Peg"));
    let state = s.model.state();
    let names = solidcraft_doc::naming::face_names(state.body("Block").unwrap());
    let painted = s.doc.appearances.faces.iter().find(|f| f.body == "Block").and_then(|f| f.name.clone()).expect("the face keeps its appearance");
    assert!(names.contains(&painted), "{painted} is a face of the base: {names:?}");
}

/// A painted face on the body leaves a design that still saves. Moving the face's appearance to
/// the base feature's face gave it that face's certificate too, and a design file keeps a
/// certificate only on a strict appearance (a configuration's): the reader refused the design,
/// so Save answered "this design would not open again, so it was not written: invalid certified
/// face appearance", and the recovery copy, which is written without being read back, could not
/// be opened either.
/// An older design names a face that names another face after a colon (`F2:blend:F1:…`, before
/// format v52) where the body now names it in parentheses (`F2:blend(F1:…)`): the renaming reads
/// both. A colour on the round of a box, saved in the older spelling, still moves to the base
/// feature's face when Remove History freezes the box (#33325 review). The older spelling is not a
/// piece of the newer one, so a check for the body's names by text would miss it and leave the
/// colour naming the removed fillet's face.
#[test]
fn remove_history_moves_a_face_name_in_an_older_spelling() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 5, 0]], "radius": 1, "name": "Round"}));
    let on_round = 1.0 - std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "appearance.assign", json!({"faces": [[10.0 - on_round, 5, on_round]], "color": "#ff0000"}));
    let mut doc = (*s.doc).clone();
    let face = doc.appearances.faces.iter_mut().find(|f| f.body == "Block").expect("the painted round");
    let name = face.name.clone().expect("a named face");
    let (head, rest) = name.split_once(":blend(").unwrap_or_else(|| panic!("a round names its edge: {name}"));
    let older = format!("{head}:blend:{}", rest.strip_suffix(')').unwrap_or(rest));
    face.name = Some(older.clone());
    *s.doc_mut() = doc;

    let out = run(&mut s, "body.remove_history", json!({"body": "Block"}));
    assert_eq!(out["broken"], json!([]), "{out}");
    let base = out["feature"].as_u64().unwrap();
    let painted = s.doc.appearances.faces.iter().find(|f| f.body == "Block").and_then(|f| f.name.clone()).expect("the face keeps its appearance");
    assert_ne!(painted, older, "the older spelling is renamed");
    assert!(painted.starts_with(&format!("F{base}:")), "{painted} names the base feature's face");
    let state = s.model.state();
    assert!(solidcraft_doc::naming::face_names(state.body("Block").unwrap()).contains(&painted), "{painted} is a face of the base");
}

#[test]
fn remove_history_leaves_a_painted_face_in_a_design_that_saves() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 5, 0]], "radius": 1, "name": "Round"}));
    run(&mut s, "appearance.assign", json!({"faces": [[5, 5, 10]], "color": "#ff0000"}));
    let out = run(&mut s, "body.remove_history", json!({"body": "Block"}));
    assert_eq!(out["broken"], json!([]), "{out}");
    let file = s.design_container(solidcraft_io::DesignCompression::Fast, false, false).unwrap_or_else(|e| panic!("the design saves: {e}"));
    let reopened = solidcraft_io::read_design(&file).unwrap();
    let painted = s.doc.appearances.faces.iter().find(|f| f.body == "Block").cloned().expect("the face keeps its appearance");
    assert_eq!(reopened.appearances.faces, std::slice::from_ref(&painted), "the file holds the appearance as the design has it");
    let state = s.model.state();
    let names = solidcraft_doc::naming::face_names(state.body("Block").unwrap());
    assert!(painted.name.as_ref().is_some_and(|name| names.contains(name)), "{painted:?} is on a face of the base: {names:?}");
    let copy = crate::recovery::capture_bytes(&s).unwrap();
    assert!(crate::recovery::restore_bytes(&copy, None).is_ok(), "the recovery copy opens");
}

/// The colour of the face of `body` at each point of `at`.
fn face_colours_at(s: &Session, body: &str, at: &[[f64; 3]]) -> Vec<Option<String>> {
    let state = s.model.state();
    let b = state.body(body).unwrap_or_else(|| panic!("no body {body}"));
    let shown = s.doc.face_colors(b);
    let colour = |p: &[f64; 3]| {
        let face = solidcraft_doc::appearance::one_face_at(b, (*p).into()).unwrap_or_else(|held| panic!("one face at {p:?}: {held:?}"));
        shown.iter().find(|(index, _)| *index == face).map(|(_, look)| look.hex())
    };
    at.iter().map(colour).collect()
}

/// A face painted and then cut in two keeps its colour on both pieces when the body's history is
/// removed, though the paint names the whole face and no face of the base feature is that one
/// (#37256). The slot goes through the place the face was painted at, so neither piece is found by
/// it. The colours stay on the same faces in the saved design.
#[test]
fn remove_history_keeps_the_colour_of_a_face_cut_in_two_since() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "length": 60, "width": 20, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "appearance.assign", json!({"body": "Block", "faces": [[30, 10, 10]], "color": "#cc3300"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 40, "height": 5, "corner": [25, -10, 6], "operation": "cut", "targets": ["Block"]}));
    // Both pieces of the top, the slot's floor and the bottom.
    let at = [[10.0, 10.0, 10.0], [50.0, 10.0, 10.0], [30.0, 10.0, 6.0], [30.0, 10.0, 0.0]];
    let red = Some("#cc3300".to_string());
    let want = vec![red.clone(), red, None, None];
    assert_eq!(face_colours_at(&s, "Block", &at), want, "before");

    let out = run(&mut s, "body.remove_history", json!({"body": "Block"}));
    assert_eq!(out["broken"], json!([]), "{out}");
    assert!(out.get("notes").is_none_or(|notes| *notes == json!([])), "no colour is lost: {out}");
    assert_eq!(face_colours_at(&s, "Block", &at), want, "after");
    let state = s.model.state();
    let body = state.body("Block").unwrap();
    let names = solidcraft_doc::naming::face_names(body);
    let looks = &s.doc.appearances.faces;
    assert_eq!(looks.len(), 2, "one appearance for each piece: {looks:?}");
    for look in looks {
        let face = solidcraft_doc::appearance::one_face_at(body, look.point).unwrap();
        assert_eq!(look.name.as_ref(), names.get(face), "each is on its own piece, at a point inside it");
    }
    let file = s.design_container(solidcraft_io::DesignCompression::Fast, false, false).unwrap_or_else(|e| panic!("the design saves: {e}"));
    assert_eq!(solidcraft_io::read_design(&file).unwrap().appearances.faces, *looks, "the file holds the appearances as the design has them");

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.appearances.faces.len(), 1, "one undo step brings back the one appearance");
    assert_eq!(face_colours_at(&s, "Block", &at), want, "undone");
}

/// One piece of a painted face painted again shows the later colour, before and after Remove
/// History, and the other two pieces the earlier one.
#[test]
fn remove_history_keeps_a_later_colour_on_one_piece_of_a_painted_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "length": 60, "width": 20, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "appearance.assign", json!({"body": "Block", "faces": [[5, 10, 10]], "color": "#cc3300"}));
    for x in [15, 40] {
        run(&mut s, "solid.box", json!({"length": 5, "width": 40, "height": 5, "corner": [x, -10, 6], "operation": "cut", "targets": ["Block"]}));
    }
    run(&mut s, "appearance.assign", json!({"body": "Block", "faces": [[30, 10, 10]], "color": "#0033cc"}));
    let at = [[5.0, 10.0, 10.0], [30.0, 10.0, 10.0], [55.0, 10.0, 10.0]];
    let want: Vec<_> = ["#cc3300", "#0033cc", "#cc3300"].map(|c| Some(c.to_string())).into();
    assert_eq!(face_colours_at(&s, "Block", &at), want, "before");
    let state = s.model.state();
    assert_eq!(s.doc.painted_faces_found(state.body("Block").unwrap()), 3, "each painted piece counts once");

    let out = run(&mut s, "body.remove_history", json!({"body": "Block"}));
    assert!(out.get("notes").is_none_or(|notes| *notes == json!([])), "no colour is lost: {out}");
    assert_eq!(face_colours_at(&s, "Block", &at), want, "after");
}

/// A face painted at three places before it was cut shows the last colour. Only that one is put on
/// both pieces, so the design does not grow by every colour the pieces hide.
#[test]
fn remove_history_puts_only_the_shown_colour_on_the_pieces_of_a_repainted_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "length": 60, "width": 20, "height": 10, "corner": [0, 0, 0]}));
    for (x, colour) in [(5, "#cc3300"), (10, "#00cc33"), (50, "#0033cc")] {
        run(&mut s, "appearance.assign", json!({"body": "Block", "faces": [[x, 10, 10]], "color": colour}));
    }
    run(&mut s, "solid.box", json!({"length": 10, "width": 40, "height": 5, "corner": [25, -10, 6], "operation": "cut", "targets": ["Block"]}));
    let at = [[10.0, 10.0, 10.0], [50.0, 10.0, 10.0]];
    let want = vec![Some("#0033cc".to_string()); 2];
    assert_eq!(face_colours_at(&s, "Block", &at), want, "before");

    let out = run(&mut s, "body.remove_history", json!({"body": "Block"}));
    assert!(out.get("notes").is_none_or(|notes| *notes == json!([])), "no colour is lost: {out}");
    assert_eq!(face_colours_at(&s, "Block", &at), want, "after");
    assert_eq!(s.doc.appearances.faces.len(), 4, "one more, for the second piece: {:?}", s.doc.appearances.faces);
}

/// Remove History still rewrites an unsorted legacy multi-face edge name (`B|A`) when its faces
/// move to the frozen base feature, rather than letting canonical re-sorting block the rename.
#[test]
fn remove_history_rewrites_unsorted_legacy_edge_names() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "On Top"}));
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Block", "edge": [5, 0, 10]}]}));
    run(&mut s, "sketch.finish", json!({}));

    // Reverse the two face tokens of the projected edge name to simulate an unsorted legacy name.
    let sketch_id = s.doc.find_feature("On Top").unwrap().id;
    let mut doc = (*s.doc).clone();
    let reversed = {
        let f = doc.feature_mut(sketch_id).unwrap();
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut f.kind else { panic!("expected sketch") };
        let link = sketch.links.first_mut().expect("projected edge link");
        let name = link.edge_name.as_deref().expect("edge name");
        let (a, b) = name.split_once('|').expect("two-face edge name");
        assert!(a < b, "starting name should be sorted: {name}");
        let unsorted = format!("{b}|{a}");
        link.edge_name = Some(unsorted.clone());
        unsorted
    };
    *s.doc_mut() = doc;

    let out = run(&mut s, "body.remove_history", json!({"body": "Block"}));
    assert_eq!(out["broken"], json!([]), "{out}");
    let base_id = out["feature"].as_u64().unwrap();
    let f = s.doc.feature(sketch_id).unwrap();
    let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &f.kind else { panic!("expected sketch") };
    let updated = sketch.links.first().and_then(|l| l.edge_name.as_deref()).expect("rewritten edge name");
    assert_ne!(updated, reversed, "unsorted legacy edge name must be rewritten");
    let parts: Vec<&str> = updated.split('|').collect();
    assert_eq!(parts.len(), 2, "two-face edge name: {updated}");
    assert!(parts[0] <= parts[1], "rewritten edge name must be canonically sorted: {updated}");
    let prefix = format!("F{base_id}:");
    assert!(parts.iter().all(|p| p.starts_with(&prefix)), "faces moved to frozen base F{base_id}: {updated}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>());
}

/// A sketch on the body's face that comes before the body's last features keeps the features
/// before it, which made its face: only the features after it go, and the sketch still builds the
/// other body.
#[test]
fn remove_history_keeps_what_a_sketch_on_the_body_needs() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10, "name": "Block Box"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [5, 5, 10]}, "name": "On Top"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [4, 4]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"profiles": [{"point": [3, 3]}], "distance": 5, "operation": "new_body", "body_name": "Peg", "name": "Peg Pad"}),
    );
    run(&mut s, "solid.fillet", json!({"edges": [[10, 5, 0]], "radius": 1, "body": "Block", "name": "Round"}));
    let (block, peg) = (body_shape(&s, "Block"), body_shape(&s, "Peg"));

    let out = run(&mut s, "body.remove_history", json!({"body": "Block"}));
    assert_eq!(out["removed"], json!(["Round"]), "{out}");
    assert_eq!(out["kept"], json!(["Block Box"]), "{out}");
    assert_eq!(out["broken"], json!([]), "{out}");
    assert_eq!(feature_names(&s), ["Block Box", "On Top", "Peg Pad", "Remove Block", "Block Base"]);
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    same_body_shape(block, body_shape(&s, "Block"));
    same_body_shape(peg, body_shape(&s, "Peg"));
}

#[test]
fn remove_history_freezes_valid_body_as_native_records_with_zero_warnings_on_reopen() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 5, 10]], "radius": 1}));
    let before = body_shape(&s, "Block");

    let out = run(&mut s, "body.remove_history", json!({"body": "Block"}));
    let base_id = out["feature"].as_u64().unwrap();
    let base = s.doc.feature(base_id).unwrap();
    let solidcraft_doc::FeatureKind::Import { step, records, .. } = &base.kind else {
        panic!("expected Import base feature, got {:?}", base.kind);
    };
    assert!(step.is_empty(), "native records base should not carry STEP text");
    let rec = records.as_ref().expect("native records payload");
    assert!(rec.native, "frozen valid body must set native: true");
    let st = s.model.state();
    let mb = st.body("Block").unwrap();
    assert!(matches!(solidcraft_kernel::failing_check(&mb.body), Ok(solidcraft_kernel::Checked::Passed)));

    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let parts: Vec<String> = archive.file_names().map(|name| name.unwrap().to_string()).collect();
    assert!(parts.iter().any(|n| n.starts_with("blobs/") && n.ends_with(".records")), "{parts:?}");

    let mut reopened = Session::new(solidcraft_io::read_design(&bytes).unwrap());
    reopened.refresh();
    same_body_shape(before, body_shape(&reopened, "Block"));
    assert!(reopened.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()));
}

#[cfg(feature = "solidcore")]
#[test]
fn remove_history_squashes_unlinked_inserted_step_import_in_place() {
    let dir = std::env::temp_dir().join(format!("solidcraft-rm-hist-step-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let step_path = dir.join("box.step");
    let box_body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let step_text = solidcraft_kernel::step_export(&[&box_body], "box").unwrap();
    std::fs::write(&step_path, step_text).unwrap();

    let mut s = Session::default();
    let ins = run(&mut s, "file.insert_step", json!({"path": step_path.to_string_lossy()}));
    let import_id = ins["feature"].as_u64().unwrap();
    let comp_id = ins["component"].as_u64().unwrap();
    let body_name = ins["created_bodies"][0].as_str().unwrap().to_string();
    assert!(s.doc.links.contains_key(&comp_id));
    let fillet = run(&mut s, "solid.fillet", json!({"edges": [[10, 5, 10]], "radius": 1, "body": body_name, "name": "Round"}));
    let fillet_id = fillet["feature"].as_u64().unwrap();
    let before = body_shape(&s, &body_name);

    // While linked, Remove History keeps the linked Import feature fixed.
    let linked_out = run(&mut s, "body.remove_history", json!({"body": body_name}));
    assert!(linked_out["remove"].is_string(), "linked import stays with a Remove feature: {linked_out}");
    assert!(!linked_out["kept"].as_array().unwrap().is_empty(), "{linked_out}");

    // Undo, break link, and run Remove History: the unlinked Import is updated in place.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "component.break_link", json!({"component": comp_id}));
    let out = run(&mut s, "body.remove_history", json!({"body": body_name}));
    assert_eq!(out["feature"], import_id, "{out}");
    assert_eq!(out["kept"], json!([]), "{out}");
    assert!(out.get("remove").is_none(), "{out}");
    assert_eq!(out["removed"], json!(["Round"]), "{out}");
    assert!(s.doc.feature(fillet_id).is_none());

    let updated = s.doc.feature(import_id).unwrap();
    assert_eq!(updated.component, comp_id);
    assert_eq!(updated.made_component, Some(comp_id));
    let solidcraft_doc::FeatureKind::Import { step, records, .. } = &updated.kind else {
        panic!("expected Import feature");
    };
    assert!(step.is_empty());
    assert!(records.as_ref().is_some_and(|r| r.native));
    same_body_shape(before, body_shape(&s, &body_name));
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()));

    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let mut reopened = Session::new(solidcraft_io::read_design(&bytes).unwrap());
    reopened.refresh();
    same_body_shape(before, body_shape(&reopened, &body_name));
    assert_eq!(reopened.doc.model_body_component(reopened.model.state().body(&body_name).unwrap()), comp_id);
    assert!(reopened.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()));

    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.feature(fillet_id).is_some(), "undo restores the fillet and original STEP import");
    let solidcraft_doc::FeatureKind::Import { step: restored_step, records: restored_records, .. } = &s.doc.feature(import_id).unwrap().kind else {
        panic!("expected Import feature");
    };
    assert!(!restored_step.is_empty());
    assert!(restored_records.is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn remove_history_keeps_step_fallback_when_body_fails_smlib_check() {
    let dir = std::env::temp_dir().join(format!("solidcraft-rm-hist-bad-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let step_path = dir.join("block.step");
    std::fs::write(&step_path, include_str!("../../../../tests/step-regressions/block_edge_off_its_face.step")).unwrap();

    let mut s = Session::default();
    let ins = run(&mut s, "file.insert_step", json!({"path": step_path.to_string_lossy()}));
    let import_id = ins["feature"].as_u64().unwrap();
    let comp_id = ins["component"].as_u64().unwrap();
    s.model.result(import_id).and_then(|r| r.import_report.clone()).unwrap().settled().unwrap();
    s.model.settle_import_checks();

    run(&mut s, "solid.move", json!({"bodies": ["Bloco"], "translate": [10, 0, 0]}));
    run(&mut s, "component.break_link", json!({"component": comp_id}));
    let out = run(&mut s, "body.remove_history", json!({"body": "Bloco"}));
    assert_eq!(out["feature"], import_id, "{out}");

    let solidcraft_doc::FeatureKind::Import { step, records, .. } = &s.doc.feature(import_id).unwrap().kind else {
        panic!("expected Import feature");
    };
    assert!(records.is_none(), "failing SMLib check must not freeze into native records");
    assert!(!step.is_empty(), "failing SMLib check must keep STEP fallback");

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "solidcore")]
#[test]
fn remove_history_does_not_replace_import_in_place_when_intermediate_feature_reads_its_topology() {
    let dir = std::env::temp_dir().join(format!("solidcraft-rm-hist-midref-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let step_path = dir.join("box.step");
    let box_body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let step_text = solidcraft_kernel::step_export(&[&box_body], "box").unwrap();
    std::fs::write(&step_path, step_text).unwrap();

    let mut s = Session::default();
    let ins = run(&mut s, "file.insert_step", json!({"path": step_path.to_string_lossy()}));
    let import_id = ins["feature"].as_u64().unwrap();
    let import_name = ins["name"].as_str().unwrap().to_string();
    let comp_id = ins["component"].as_u64().unwrap();
    let import_body = ins["created_bodies"][0].as_str().unwrap().to_string();
    run(&mut s, "component.break_link", json!({"component": comp_id}));

    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 20, 0], "body_name": "Other"}));
    run(&mut s, "solid.move", json!({"bodies": ["Other"], "about": {"edge": [10, 5, 10], "body": import_body}, "axis": [0, 1, 0], "angle": 90}));
    assert!(s.doc.features.iter().any(|f| serde_json::to_value(f).unwrap().to_string().contains(&format!("F{import_id}:"))));
    let other_before = s.model.state().body("Other").unwrap().measure().unwrap();

    run(&mut s, "solid.move", json!({"bodies": [import_body.clone()], "translate": [50, 0, 0]}));
    let import_before = body_shape(&s, &import_body);

    let out = run(&mut s, "body.remove_history", json!({"body": import_body}));
    assert_ne!(out["feature"], import_id, "{out}");
    assert_eq!(out["kept"], json!([import_name]), "import must stay fixed when an intermediate feature reads its edge: {out}");
    assert!(out["remove"].is_string(), "{out}");
    same_body_shape(import_before, body_shape(&s, &import_body));
    let other_after = s.model.state().body("Other").unwrap().measure().unwrap();
    assert!((other_after.centroid.x - other_before.centroid.x).abs() < 1e-5);
    assert!((other_after.centroid.y - other_before.centroid.y).abs() < 1e-5);
    assert!((other_after.centroid.z - other_before.centroid.z).abs() < 1e-5);

    let _ = std::fs::remove_dir_all(&dir);
}

/// A design file holds at most `MAX_FEATURES` timeline folders, so `timeline.group` stops there
/// instead of making a design that saves and does not open again.
#[test]
fn timeline_folders_stop_at_what_a_design_file_holds() {
    let mut s = Session::default();
    let cap = solidcraft_doc::MAX_FEATURES;
    let folders = (0..cap as u64 - 1).map(|i| solidcraft_doc::TimelineGroup {
        id: ObjectId::numbered(1_000 + i),
        name: format!("Folder{i}"),
        parent: None,
        features: Vec::new(),
        joints: Vec::new(),
    });
    let doc = s.doc_mut();
    doc.timeline_groups.extend(folders);
    doc.next_id = 1_000 + cap as u64;
    run(&mut s, "timeline.group", json!({"name": "Last"}));
    assert_eq!(s.doc.timeline_groups.len(), cap);
    let error = s.execute("timeline.group", &json!({"name": "One too many"})).unwrap_err().to_string();
    assert!(error.contains("at most"), "{error}");
    assert_eq!(s.doc.timeline_groups.len(), cap);
    solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
}

/// Reordering a later linked sub-assembly earlier than an existing same-named linked sub-assembly
/// must preserve the existing body's name (`Bolt`) and keep the moved sub-assembly's disambiguated
/// name (`Bolt (2)`), so root body patterns (and chained patterns) seeded on `Bolt` keep every copy
/// in `inspect.measure` and `assembly.mass_properties` with zero timeline errors or warnings.
#[test]
fn reordering_a_later_linked_subassembly_earlier_keeps_body_names_and_pattern_copies() {
    let dir = std::env::temp_dir().join(format!("solidcraft-reorder-link-pattern-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let save_part = |name: &str| {
        let path = dir.join(format!("{name}.sc"));
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Bolt"}));
        run(&mut part, "file.save", json!({"path": path.to_string_lossy()}));
        path
    };
    let (p1, p2) = (save_part("S1"), save_part("S2"));

    let mut s = Session::default();
    let s1 = run(&mut s, "component.insert_design", json!({"path": p1.to_string_lossy(), "name": "S1"}));
    let occ_s1 = s1["occurrence"].as_u64().unwrap();
    let f_s1 = s.doc.find_feature("S1").unwrap().id;
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Bolt"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20, "body_names": ["PAT#1"], "name": "Pat1"}),
    );
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["PAT#1"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 20, "body_names": ["PAT#2"], "name": "Pat2"}),
    );
    run(&mut s, "component.insert_design", json!({"path": p2.to_string_lossy(), "name": "S2", "translate": [40, 0, 0]}));
    let f_s2 = s.doc.find_feature("S2").unwrap().id;

    let pat1 = s.doc.find_feature("Pat1").unwrap();
    assert!(
        matches!(&pat1.kind, solidcraft_doc::FeatureKind::Pattern { bodies, placements, .. } if bodies.len() == 1 && bodies[0] == "Bolt" && placements == &[vec![occ_s1]]),
        "{:?}",
        pat1.kind
    );
    assert_eq!(pat1.body_names, ["PAT#1"]);

    // Legacy-style copy where both linked Import features still carry unpinned `["Bolt"]`.
    let mut legacy_doc = (*s.doc).clone();
    for f in &mut legacy_doc.features {
        if matches!(f.kind, solidcraft_doc::FeatureKind::Import { .. }) {
            f.body_names = vec!["Bolt".into()];
        }
    }
    let legacy_json = legacy_doc.to_json();

    let assert_intact = |s: &mut Session, label: &str| {
        assert_eq!(s.doc.features.first().map(|f| f.id), Some(f_s2), "{label}: S2 moved to rank 0");
        for r in &s.model.results {
            assert!(r.error.is_none(), "{label}: feature `{}` failed: {:?}", r.name, r.error);
            assert!(r.warning.is_none(), "{label}: feature `{}` warned: {:?}", r.name, r.warning);
        }
        let st = s.model.state();
        let s1_bodies: Vec<&str> = st.bodies.iter().filter(|b| b.feature == f_s1).map(|b| b.name.as_str()).collect();
        let s2_bodies: Vec<&str> = st.bodies.iter().filter(|b| b.feature == f_s2).map(|b| b.name.as_str()).collect();
        assert_eq!(s1_bodies, ["Bolt"], "{label}: S1 must keep Bolt");
        assert_eq!(s2_bodies, ["Bolt (2)"], "{label}: S2 must keep Bolt (2)");

        let measured = run(s, "inspect.measure", json!({}));
        assert_eq!(measured["body_count"], 4, "{label}: {measured}");
        let mut measure_names: Vec<String> =
            measured["bodies"].as_array().unwrap().iter().filter_map(|b| b["name"].as_str().map(str::to_string)).collect();
        measure_names.sort();
        assert_eq!(measure_names, ["Bolt", "Bolt (2)", "PAT#1", "PAT#2"], "{label} inspect.measure");
        let vol = measured["total"]["volume_mm3"].as_f64().unwrap();
        assert!((vol - 4000.0).abs() < 1e-3, "{label}: expected 4000 mm3, got {vol}");

        let mass = run(s, "assembly.mass_properties", json!({}));
        let mut mass_names: Vec<String> = mass["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|o| o["bodies"].as_array().into_iter().flatten())
            .filter_map(|b| b["name"].as_str().map(str::to_string))
            .collect();
        mass_names.sort();
        assert_eq!(mass_names, ["Bolt", "Bolt (2)", "PAT#1", "PAT#2"], "{label} assembly.mass_properties");
        let mass_vol: f64 = mass["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|o| o["bodies"].as_array().into_iter().flatten())
            .filter_map(|b| b["volume_mm3"].as_f64())
            .sum();
        assert!((mass_vol - 4000.0).abs() < 1e-3, "{label}: expected 4000 mm3 in mass_properties, got {mass_vol}");
    };

    // 1. Live session: timeline.reorder + compute_all + undo/redo.
    run(&mut s, "timeline.reorder", json!({"feature": f_s2, "position": 0}));
    assert_intact(&mut s, "live reorder");
    run(&mut s, "timeline.compute_all", json!({}));
    assert_intact(&mut s, "live reorder compute_all");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.features.first().map(|f| f.id), Some(f_s1));
    run(&mut s, "edit.redo", json!({}));
    assert_intact(&mut s, "live redo");

    // 2. Unpinned legacy doc in memory: timeline.reorder to rank 0.
    let mut raw_reorder = Session::new(solidcraft_doc::Document::from_json(&legacy_json).unwrap());
    run(&mut raw_reorder, "timeline.reorder", json!({"feature": f_s2, "position": 0}));
    assert_intact(&mut raw_reorder, "legacy timeline.reorder");
    run(&mut raw_reorder, "timeline.compute_all", json!({}));
    assert_intact(&mut raw_reorder, "legacy timeline.reorder compute_all");

    // 3. Unpinned legacy doc in memory: timeline.move_many to rank 0.
    let mut raw_move = Session::new(solidcraft_doc::Document::from_json(&legacy_json).unwrap());
    run(&mut raw_move, "timeline.move_many", json!({"features": [f_s2], "position": 0}));
    assert_intact(&mut raw_move, "legacy timeline.move_many");

    // 4. Unpinned legacy doc in memory: timeline.reorder_many to rank 0.
    let mut raw_many = Session::new(solidcraft_doc::Document::from_json(&legacy_json).unwrap());
    run(&mut raw_many, "timeline.reorder_many", json!({"features": [f_s2], "position": 0}));
    assert_intact(&mut raw_many, "legacy timeline.reorder_many");

    // 5. Rolled-back unpinned legacy doc: moving S2 past the marker to rank 0 keeps names intact.
    let mut rolled_doc = solidcraft_doc::Document::from_json(&legacy_json).unwrap();
    rolled_doc.marker = Some(3);
    let mut rolled = Session::new(rolled_doc);
    run(&mut rolled, "timeline.reorder", json!({"feature": f_s2, "position": 0, "active": true}));
    assert_intact(&mut rolled, "rolled-back legacy timeline.reorder");

    // 6. Rolled-back doc where active prefix is already pinned (`names_pinned` warm) while S2 past
    //    the marker has empty or blank `body_names`: pinning must still evaluate and pin S2 before
    //    reordering so S2 keeps `Bolt (2)` and S1 keeps `Bolt`.
    let mut empty_rolled_doc = solidcraft_doc::Document::from_json(&legacy_json).unwrap();
    empty_rolled_doc.feature_mut(f_s2).unwrap().body_names.clear();
    empty_rolled_doc.marker = Some(3);
    let mut empty_rolled = Session::new(empty_rolled_doc);
    empty_rolled.pin_body_names();
    assert!(empty_rolled.doc.feature(f_s2).unwrap().body_names.is_empty(), "S2 stays unpinned past marker before reorder");
    run(&mut empty_rolled, "timeline.reorder", json!({"feature": f_s2, "position": 0, "active": true}));
    assert_intact(&mut empty_rolled, "rolled-back unpinned-empty S2 timeline.reorder");

    let mut blank_rolled_doc = solidcraft_doc::Document::from_json(&legacy_json).unwrap();
    blank_rolled_doc.feature_mut(f_s2).unwrap().body_names = vec!["".into()];
    blank_rolled_doc.marker = Some(3);
    let mut blank_rolled = Session::new(blank_rolled_doc);
    blank_rolled.pin_body_names();
    run(&mut blank_rolled, "timeline.reorder_many", json!({"features": [f_s2], "position": 0, "active": true}));
    assert_intact(&mut blank_rolled, "rolled-back blank S2 timeline.reorder_many");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Moving a feature so a multi-body pattern would newly leave out one of its source bodies must
/// not silently succeed with zero errors: `timeline.reorder`, `timeline.reorder_many` and
/// `timeline.move_many` all refuse it unless `allow_errors: true` is passed.
#[test]
fn reordering_refuses_when_a_multi_body_pattern_would_silently_drop_a_copy() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Bolt", "name": "BoltBox"}));
    run(&mut s, "solid.box", json!({"corner": [40, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Plate", "name": "PlateBox"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Bolt", "Plate"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20, "body_names": ["PAT#1", "PAT#2"], "name": "PatMulti"}),
    );

    for (cmd, params) in [
        ("timeline.reorder", json!({"feature": "BoltBox", "position": 2})),
        ("timeline.reorder_many", json!({"features": ["BoltBox"], "position": 3})),
        ("timeline.move_many", json!({"features": ["BoltBox"], "position": 3})),
    ] {
        let err = s.execute(cmd, &params).unwrap_err().to_string();
        assert!(err.contains("PatMulti"), "{cmd} must refuse dropping a pattern body: {err}");
    }
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["body_count"], 4, "all copies stay intact after refused reorders: {measured}");

    let allowed = run(&mut s, "timeline.reorder", json!({"feature": "BoltBox", "position": 2, "allow_errors": true}));
    let broken = allowed["broken"].as_array().unwrap();
    assert!(broken.iter().any(|b| b["feature"] == "PatMulti"), "allow_errors must report PatMulti in broken: {allowed}");
}

/// Single-feature `timeline.reorder` must check the full history past the rollback marker just as
/// `timeline.reorder_many` and `timeline.move_many` do, so moving a source body past a rolled-back
/// multi-body pattern is refused unless `allow_errors: true` is passed.
#[test]
fn rolled_back_single_feature_reorder_refuses_dropping_a_pattern_copy_past_the_marker() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Bolt", "name": "BoltBox"}));
    run(&mut s, "solid.box", json!({"corner": [40, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Plate", "name": "PlateBox"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Bolt", "Plate"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20, "body_names": ["PAT#1", "PAT#2"], "name": "PatMulti"}),
    );

    // Roll back past `PatMulti`, both with `PatMulti` right behind the marker and with it still
    // behind the marker after the candidate move (`marker = Some(1)`).
    for pos in [2, 1] {
        run(&mut s, "timeline.roll_to", json!({"position": pos}));
        assert_eq!(s.doc.marker, Some(pos));
        let before = s.doc.clone();
        let err = s.execute("timeline.reorder", &json!({"feature": "BoltBox", "position": 2})).unwrap_err().to_string();
        assert!(err.contains("PatMulti"), "marker={pos}: timeline.reorder must refuse breaking rolled-back PatMulti: {err}");
        assert_eq!(s.doc, before, "marker={pos}: refused reorder must leave document unchanged");
    }

    // With `allow_errors: true`, the move proceeds and reports the rolled-back pattern in `broken`.
    let allowed = run(&mut s, "timeline.reorder", json!({"feature": "BoltBox", "position": 2, "allow_errors": true}));
    let broken = allowed["broken"].as_array().unwrap();
    assert!(broken.iter().any(|b| b["feature"] == "PatMulti"), "allow_errors must report rolled-back PatMulti: {allowed}");

    // Undoing and rolling forward restores all four bodies intact.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "timeline.roll_to", json!({"position": "end"}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["body_count"], 4, "all copies stay intact after undo + roll forward: {measured}");
}

#[test]
fn timeline_edit_refuses_blend_edge_picks_past_history_marker_and_succeeds_just_before_feature() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [10, 5, 10], "length": 20, "width": 20, "height": 10, "operation": "join", "name": "Boss"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 5, 20]], "distance": 1, "name": "Bevel"}));

    let bevel_id = s.doc.find_feature("Bevel").unwrap().id;
    let initial_names = s.doc.feature(bevel_id).unwrap().edge_names.clone();
    let initial_refs = s.doc.feature(bevel_id).unwrap().edge_refs.clone();
    assert_eq!(initial_names.len(), 1);
    assert!(!initial_names[0].is_empty(), "{initial_names:?}");

    // Roll back before Boss so active geometry preceding Bevel is unbuilt.
    run(&mut s, "timeline.rollback", json!({"feature": "Plate"}));
    assert_eq!(s.doc.marker, Some(1));
    let doc_at_plate = s.doc.clone();

    // Editing edges (new or re-sent) must refuse rather than snapping to Plate's marker geometry.
    for edges in [json!([[20, 25, 20]]), json!([[20, 5, 20]])] {
        let err = s.execute("timeline.edit", &json!({"feature": "Bevel", "set": {"edges": edges}})).unwrap_err().to_string();
        assert!(err.contains("Bevel") && err.contains("history marker"), "{err}");
        assert_eq!(s.doc, doc_at_plate, "refused edit must leave the document untouched");
    }

    // Non-geometric edits on the rolled-back chamfer still work and preserve persistent names.
    run(&mut s, "timeline.edit", json!({"feature": "Bevel", "set": {"distance": "2"}}));
    assert_eq!(s.doc.marker, Some(1));
    assert_eq!(s.doc.feature(bevel_id).unwrap().edge_names, initial_names);
    assert_eq!(s.doc.feature(bevel_id).unwrap().edge_refs, initial_refs);

    // Moving the marker to just before Bevel builds Boss so Bevel's edge picks resolve accurately.
    run(&mut s, "timeline.rollback", json!({"feature": "Boss"}));
    assert_eq!(s.doc.marker, Some(2));
    run(&mut s, "timeline.edit", json!({"feature": "Bevel", "set": {"edges": [[20, 25, 20]]}}));
    assert_eq!(s.doc.marker, Some(2));
    let updated_names = s.doc.feature(bevel_id).unwrap().edge_names.clone();
    assert_ne!(updated_names, initial_names, "the newly picked edge must replace the old name");

    // Rolling to the end builds Bevel cleanly with the updated edge and distance.
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    let result = s.model.result(bevel_id).unwrap();
    assert!(result.error.is_none(), "{:?}", result.error);
    assert!(result.warning.is_none(), "{:?}", result.warning);
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let expected = 40.0 * 30.0 * 10.0 + 20.0 * 20.0 * 10.0 - 0.5 * 2.0 * 2.0 * 20.0;
    assert!((volume - expected).abs() < 1e-4, "{volume} != {expected}");
}

#[test]
fn timeline_edit_refuses_face_and_profile_picks_past_history_marker() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [10, 5, 10], "length": 20, "width": 20, "height": 10, "operation": "join", "name": "Boss"}));
    run(&mut s, "solid.shell", json!({"faces": [[20, 15, 20]], "thickness": 2, "name": "Hollow"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SlotSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [8, 8]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "SlotSketch", "distance": 5, "operation": "new", "name": "Pad"}));

    let hollow_id = s.doc.find_feature("Hollow").unwrap().id;
    let initial_faces = s.doc.feature(hollow_id).unwrap().face_names.clone();
    assert!(!initial_faces.is_empty());

    // Roll back to Plate so Boss, Hollow, SlotSketch, and Pad are all past the marker.
    run(&mut s, "timeline.rollback", json!({"feature": "Plate"}));
    assert_eq!(s.doc.marker, Some(1));
    let doc_at_plate = s.doc.clone();

    // Face pick edits on Hollow are refused while Boss is rolled back.
    let err = s.execute("timeline.edit", &json!({"feature": "Hollow", "set": {"faces": [[20, 15, 0]]}})).unwrap_err().to_string();
    assert!(err.contains("Hollow") && err.contains("history marker"), "{err}");
    assert_eq!(s.doc, doc_at_plate);

    // Profile pick edits on Pad are refused while SlotSketch is rolled back.
    let err = s.execute("timeline.edit", &json!({"feature": "Pad", "set": {"profiles": [0]}})).unwrap_err().to_string();
    assert!(err.contains("Pad") && err.contains("history marker"), "{err}");
    assert_eq!(s.doc, doc_at_plate);

    // Non-geometric edits on both rolled-back features still succeed.
    run(&mut s, "timeline.edit", json!({"feature": "Hollow", "set": {"thickness": "1.5"}}));
    run(&mut s, "timeline.edit", json!({"feature": "Pad", "set": {"extent.distance": "8"}}));
    assert_eq!(s.doc.feature(hollow_id).unwrap().face_names, initial_faces);

    // If the only feature between the marker and Hollow is suppressed, state_before(Hollow) is exact.
    run(&mut s, "timeline.suppress", json!({"feature": "Boss", "suppressed": true}));
    run(&mut s, "timeline.edit", json!({"feature": "Hollow", "set": {"faces": [[20, 15, 10]]}}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    let result = s.model.result(hollow_id).unwrap();
    assert!(result.error.is_none(), "{:?}", result.error);
    assert!(result.warning.is_none(), "{:?}", result.warning);
}

#[cfg(feature = "solidcore")]
/// Repeated `timeline.dependents` calls followed by `timeline.delete` must not pin superseded
/// alternate timelines or historical intermediate kernel forms in `EvalCache`.
#[test]
fn repeated_dependents_checks_do_not_pin_superseded_timelines_before_delete() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 10, "name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [5, 5, 10], "length": 10, "width": 10, "height": 5, "operation": "join", "name": "BossA"}));
    run(&mut s, "solid.box", json!({"corner": [25, 5, 10], "length": 10, "width": 10, "height": 5, "operation": "join", "name": "BossB"}));
    run(&mut s, "solid.box", json!({"corner": [45, 5, 10], "length": 10, "width": 10, "height": 5, "operation": "join", "name": "BossC"}));
    run(&mut s, "solid.box", json!({"corner": [65, 15, -1], "length": 10, "width": 10, "height": 12, "operation": "cut", "name": "Slot"}));

    *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
    s.model.results[0].state.bodies[0].body.smlib().unwrap();

    for feature in ["BossA", "BossB", "BossC"] {
        let report = run(&mut s, "timeline.dependents", json!({"feature": feature}));
        assert_eq!(report, json!({"deleted_with_it": [], "would_fail": []}), "{feature}: {report}");
        assert!(s.model.cache.lock().unwrap().len() <= 1);
    }
    assert!(
        !s.model.results[0].state.bodies[0].body.holds_kernel_form(),
        "intermediate historical body should release its kernel form after release_left"
    );

    let deleted = run(&mut s, "timeline.delete", json!({"features": ["BossB"]}));
    assert!(deleted.get("failing").is_none(), "delete should succeed with 0 errors: {deleted}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 32_000.0).abs() < 1e-3, "expected 32000 mm3 after deleting BossB, got {volume}");
}

/// An assembly for Package without history: Plate (a box with a hole, placed at x 100) holding
/// Pin (a box, moved 5, 5 in it, held by a rigid joint), and Other (a box) at the root.
fn flatten_assembly() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "plate_h", "expression": "12 mm"}));
    let plate = run(&mut s, "component.create", json!({"name": "Plate", "grounded": false}));
    let (plate, plate_occ) = (plate["component"].as_u64().unwrap(), plate["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "plate_h", "body_name": "PlateBody"}));
    run(&mut s, "solid.cylinder", json!({"base": [20, 15, -1], "radius": 4, "height": 20, "operation": "cut", "targets": ["PlateBody"]}));
    let pin = run(&mut s, "component.create", json!({"name": "Pin", "parent": plate}));
    let pin_occ = pin["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 20, "body_name": "PinBody"}));
    run(&mut s, "occurrence.move", json!({"occurrence": pin_occ, "translate": [5, 5, 0]}));
    run(
        &mut s,
        "joint.create",
        json!({"name": "PinHold", "type": "rigid", "a": {"occurrence": plate_occ, "point": [0, 0, 0]}, "b": {"occurrence": pin_occ, "point": [5, 5, 0]}, "quiet": true}),
    );
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Other"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "OtherBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": plate_occ, "translate": [100, 0, 0]}));
    s
}

/// Each body where the design shows it: its box (rounded to µm) and whether it is a mesh.
fn placed_bodies(s: &Session) -> std::collections::BTreeMap<String, ([i64; 6], bool)> {
    let r = |v: f64| (v * 1000.0).round() as i64;
    s.world_state()
        .unwrap()
        .bodies
        .iter()
        .map(|b| {
            let m = b.mesh_bounds();
            (b.name.clone(), ([r(m.min.x), r(m.min.y), r(m.min.z), r(m.max.x), r(m.max.y), r(m.max.z)], b.body.is_mesh()))
        })
        .collect()
}

/// Package without history (#23179): the copy has one base feature per body and nothing else in
/// its timeline, no parameters or links; the B-rep bodies are the same exact solids, the one asked
/// for as a mesh is a mesh body, every body stands where it stood, the components and their
/// placements stay, and the design it came from is not changed. Saved and opened again, it is
/// the same.
#[test]
fn package_without_history_keeps_each_body_as_brep_or_mesh_and_the_assembly() {
    use crate::cmd::package_flatten::{BodyKind, FlattenOptions, flattened};
    use solidcraft_doc::FeatureKind;
    use std::collections::BTreeMap;

    let s = flatten_assembly();
    let design = s.doc.clone();
    let before = placed_bodies(&s);
    let plate = body_shape(&s, "PlateBody");
    let opts = FlattenOptions { bodies: BTreeMap::from([("PinBody".to_string(), BodyKind::Mesh)]), ..FlattenOptions::default() };
    let out = flattened(&s, &opts).unwrap();
    assert_eq!(s.doc, design, "the design it came from is not changed");
    let mut breps = out.breps.clone();
    breps.sort();
    assert_eq!(breps, ["OtherBody", "PlateBody"]);
    assert_eq!(out.meshes, ["PinBody"]);
    // A mesh body is in it, so the joints stay out unless asked for, and the reply says so.
    assert!(out.left_out.iter().any(|l| l.contains("joints")), "{:?}", out.left_out);

    let dir = std::env::temp_dir().join(format!("solidcraft-flatten-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("flat.sc");
    let mut copy = out.session;
    run(&mut copy, "file.save_as", json!({"path": path, "cache": false}));
    let mut back = Session::default();
    run(&mut back, "doc.open", json!({"path": path}));
    for f in [&copy, &back] {
        assert!(f.model.results.iter().all(|r| r.error.is_none()));
        assert_eq!(f.doc.features.len(), 3, "one base feature per body: {:?}", feature_names(f));
        assert!(f.doc.features.iter().all(|x| matches!(x.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. })));
        assert!(f.doc.params.is_empty() && f.doc.links.is_empty() && f.doc.configs.is_empty());
        assert!(f.doc.assembly.joints.is_empty());
        assert_eq!(
            f.doc.components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            design.components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>()
        );
        assert_eq!(f.doc.occurrences.len(), design.occurrences.len());
        assert_eq!(placed_bodies(f), before.iter().map(|(n, (bx, _))| (n.clone(), (*bx, n == "PinBody"))).collect(), "every body where it stood");
        same_body_shape(plate, body_shape(f, "PlateBody"));
        let pin = f.model.state();
        assert!(pin.body("PinBody").unwrap().body.is_mesh());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Package without history keeps the joints when every body stays exact, and refuses a body
/// name the design doesn't have and a design that still has links, changing nothing.
#[test]
fn package_without_history_keeps_joints_for_brep_and_refuses_unknown_bodies() {
    use crate::cmd::package_flatten::{BodyKind, FlattenOptions, flattened};
    use std::collections::BTreeMap;

    let s = flatten_assembly();
    let out = flattened(&s, &FlattenOptions::default()).unwrap();
    assert!(out.meshes.is_empty() && out.left_out.is_empty(), "{:?}", out.left_out);
    assert_eq!(out.session.doc.assembly.joints.iter().map(|j| j.name.as_str()).collect::<Vec<_>>(), ["PinHold"]);
    assert_eq!(placed_bodies(&out.session), placed_bodies(&s));

    let all_mesh = flattened(&s, &FlattenOptions { default: BodyKind::Mesh, joints: Some(true), ..FlattenOptions::default() }).unwrap();
    assert_eq!(all_mesh.meshes.len(), 3);
    assert!(all_mesh.session.model.state().bodies.iter().all(|b| b.body.is_mesh()));

    let unknown = FlattenOptions { bodies: BTreeMap::from([("Nope".to_string(), BodyKind::Mesh)]), ..FlattenOptions::default() };
    assert!(flattened(&s, &unknown).err().unwrap().to_string().contains("Nope"));
    let mut linked = s.scratch();
    linked.doc_mut().links.insert(1, solidcraft_doc::DesignLink::default());
    assert!(flattened(&linked, &FlattenOptions::default()).is_err());
}

/// Packaging without history takes the welds and the weld sequence with it (#29436): a flattened
/// copy never keeps a weld_sequence pointing at welds it no longer has.
#[test]
fn package_without_history_clears_the_weld_sequence_with_the_welds() {
    use crate::cmd::package_flatten::{FlattenOptions, flattened};
    use solidcraft_doc::weld::{WeldRecord, WeldSettings};

    let mut s = flatten_assembly();
    let settings = WeldSettings::default();
    settings.validate().unwrap();
    s.doc_mut().welds.push(WeldRecord {
        id: 7,
        number: 1,
        label: None,
        settings,
        symbol: None,
        symbol_place: None,
        suppressed: false,
        symbol_deleted: false,
        review: None,
        tests: Vec::new(),
    });
    s.doc_mut().weld_sequence = vec![7];
    let out = flattened(&s, &FlattenOptions::default()).unwrap();
    assert!(out.left_out.iter().any(|l| l.contains("weld")), "{:?}", out.left_out);
    assert!(out.session.doc.welds.is_empty());
    assert!(out.session.doc.weld_sequence.is_empty(), "no sequence left pointing at welds that are gone");
}

/// `direction: null` on a hole (#24113) clears an explicit direction: the hole drills along its
/// face's normal again, in one undoable step.
#[test]
fn a_null_hole_direction_goes_back_to_the_faces_normal_in_one_undoable_step() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [30, 20, 10], "diameter": 4, "direction": [0.25881904510252074, 0.0, -0.9659258262890683], "name": "Tilted"}),
    );
    let first = |s: &mut Session| run(s, "inspect.holes", json!({}))["holes"][0].clone();
    let leaning = first(&mut s);
    assert_eq!(leaning["off_normal"], true, "{leaning}");
    assert!((leaning["normal_deviation_deg"].as_f64().unwrap() - 15.0).abs() < 0.01, "{leaning}");

    run(&mut s, "timeline.edit", json!({"feature": "Tilted", "set": {"direction": null}}));
    let square = first(&mut s);
    assert_eq!(square["off_normal"], false, "{square}");
    assert!(square["normal_deviation_deg"].as_f64().unwrap() < 1e-3, "{square}");
    assert_eq!(square["axis"], json!([0.0, 0.0, -1.0]), "{square}");
    // The feature keeps the face's direction as numbers, so a saved design reads it back.
    let feature = s.doc.find_feature("Tilted").unwrap();
    let solidcraft_doc::FeatureKind::Hole { direction, .. } = &feature.kind else { panic!("{feature:?}") };
    let d = solidcraft_doc::literal_dir(direction).unwrap();
    assert!(d.x.abs() < 1e-9 && d.y.abs() < 1e-9 && (d.z + 1.0).abs() < 1e-9, "{d:?}");

    // One undo brings the lean back, and redo clears it again.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(first(&mut s)["off_normal"], true);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(first(&mut s)["off_normal"], false);
}

/// A hole at sketch points has no face direction to go back to: `direction: null` is refused.
#[test]
fn a_null_direction_on_a_hole_at_sketch_points_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 6, "body_name": "Plate", "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 6, "name": "HolePts"}));
    run(&mut s, "sketch.point", json!({"point": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "HolePts", "diameter": 3, "name": "Pts"}));
    let e = s.execute("timeline.edit", &json!({"feature": "Pts", "set": {"direction": null}})).unwrap_err().to_string();
    assert!(e.contains("sketch points"), "{e}");
}

#[test]
fn undo_and_redo_report_how_many_commands_a_grouped_step_holds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"}));
    for name in ["Box1", "Box2", "Box3"] {
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": name}));
    }
    assert_eq!(s.doc.features.len(), 4);

    let first = s.undo.len() - 3;
    s.undo.truncate(first + 1);
    s.undo[first].label = "Group".into();
    s.undo[first].steps = 3;

    let undone = run(&mut s, "edit.undo", json!({}));
    assert_eq!(undone["undone"], "Group");
    assert_eq!(undone["undone_steps"], 3);
    assert_eq!(s.doc.features.len(), 1);

    let redone = run(&mut s, "edit.redo", json!({}));
    assert_eq!(redone["redone"], "Group");
    assert_eq!(redone["redone_steps"], 3);
    assert_eq!(s.doc.features.len(), 4);

    let undone_again = run(&mut s, "edit.undo", json!({}));
    assert_eq!(undone_again["undone"], "Group");
    assert_eq!(undone_again["undone_steps"], 3);
    assert_eq!(s.doc.features.len(), 1);

    let single_undo = run(&mut s, "edit.undo", json!({}));
    assert!(single_undo.get("undone_steps").is_none(), "single step omits undone_steps: {single_undo}");
    assert!(s.doc.features.is_empty());

    let single_redo = run(&mut s, "edit.redo", json!({}));
    assert!(single_redo.get("redone_steps").is_none(), "single step omits redone_steps: {single_redo}");
}

/// How many features an action computed: what its reply says it rebuilt (an edit is computed on
/// a copy of the session, whose results the session then takes), else what the session's model
/// computed while it ran. A result reused, taken from the cache or made by applying what a
/// feature changed before to the model as it is now is not computed.
/// (An undo may put back a model of the step it returns to, with its own running count: then the
/// last evaluation's count is the one read.)
fn computed_by(s: &mut Session, id: &str, params: Value) -> usize {
    let before = s.model.recomputed;
    s.evaluations = 0;
    let reply = run(s, id, params);
    let evaluated = if s.evaluations > 0 { s.model.last_recomputed } else { 0 };
    let session = s.model.recomputed.saturating_sub(before).max(evaluated);
    reply.get("recomputed").and_then(Value::as_u64).map_or(session, |n| usize::try_from(n).unwrap())
}

/// The owner's question: does a change build again what is already built? An S-curve wall, its
/// long top edges filleted, a plate joined under it and ten small features after: each action
/// computes only the features it changed and those after them, starting from the results before
/// them, and the rest (undo, redo, the history marker, unsuppressing, picking, measuring,
/// renaming, a colour, saving and opening with the model) compute nothing.
#[test]
fn each_action_computes_only_the_features_it_changes() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SCurve"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [20, 15], [40, 0], [60, -15], [80, 0]], "ids": ["s1"]}));
    let offset = run(&mut s, "sketch.offset", json!({"curves": ["s1"], "distance": "6 mm", "chain": true}));
    let offset = offset["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.line", json!({"points": ["s1.start", format!("{offset}.start")]}));
    run(&mut s, "sketch.line", json!({"points": [format!("{offset}.end"), "s1.end"]}));
    run(&mut s, "sketch.finish", json!({}));
    let step = computed_by;
    step(&mut s, "solid.extrude", json!({"sketch": "SCurve", "distance": 20, "name": "Wall"}));
    // The middle of the spline's top edge, and of its offset's (6 mm over the crest at x = 20).
    let mut add = vec![("solid.fillet", json!({"edges": [[20, 15, 20], [20, 21, 20]], "radius": 2, "name": "Round"}))];
    add.push(("solid.box", json!({"corner": [-10, -30, -10], "length": 100, "width": 60, "height": 10, "operation": "join", "name": "Base"})));
    for (i, [x, y]) in [[-5, -25], [85, -25], [-5, 25], [85, 25]].into_iter().enumerate() {
        add.push(("solid.hole", json!({"position": [x, y, 0], "direction": [0, 0, -1], "diameter": 4, "depth": 6, "name": format!("H{}", i + 1)})));
    }
    for (i, (corner, l, w)) in [([20, -28, -3], 10, 4), ([50, 24, -3], 10, 4), ([86, -5, -3], 3, 10)].into_iter().enumerate() {
        add.push(("solid.box", json!({"corner": corner, "length": l, "width": w, "height": 3, "operation": "cut", "name": format!("P{}", i + 1)})));
    }
    for (i, edge) in [[40, -30, -10], [40, 30, -10], [-10, 0, -10]].into_iter().enumerate() {
        add.push(("solid.chamfer", json!({"edges": [edge], "distance": 1, "name": format!("C{}", i + 1)})));
    }
    add.push(("solid.hole", json!({"position": [40, -20, 0], "direction": [0, 0, -1], "diameter": 3, "depth": 4, "name": "H5"})));
    // (a) Each feature added at the end is the only one computed.
    for (id, params) in add {
        let name = params["name"].as_str().unwrap().to_string();
        assert_eq!(step(&mut s, id, params), 1, "adding {name}");
    }
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().find(|r| r.error.is_some()));
    let after = |s: &Session, from: &str| s.doc.features.iter().skip_while(|f| f.name != from).count();
    let (from_h2, from_base) = (after(&s, "H2"), after(&s, "Base"));
    assert_eq!((from_h2, from_base), (10, 12));
    // (b) The last feature edited: only it.
    assert_eq!(step(&mut s, "timeline.edit", json!({"feature": "H5", "set": {"diameter": "3.5"}})), 1);
    // (c) A feature in the middle: it and those after it, from the fillet's result as it was.
    assert_eq!(step(&mut s, "timeline.edit", json!({"feature": "H2", "set": {"diameter": "5"}})), from_h2);
    assert_eq!(step(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"height": "12"}})), from_base);
    // (d) Undo and redo take the results back.
    assert_eq!(step(&mut s, "edit.undo", json!({})), 0);
    assert_eq!(step(&mut s, "edit.redo", json!({})), 0);
    assert_eq!(step(&mut s, "edit.undo", json!({})), 0);
    // (e) The history marker back and forward.
    assert_eq!(step(&mut s, "timeline.roll_to", json!({"feature": "Base"})), 0);
    assert_eq!(step(&mut s, "timeline.roll_to", json!({"position": "end"})), 0);
    // (f) Suppressing builds what came after it without it; unsuppressing takes the results back.
    assert_eq!(step(&mut s, "timeline.suppress", json!({"feature": "H2", "suppressed": true})), from_h2 - 1);
    assert_eq!(step(&mut s, "timeline.suppress", json!({"feature": "H2", "suppressed": false})), 0);
    // (h) Picking, hovering and measuring; (i) a rename and a colour.
    let body = s.model.state().bodies[0].name.clone();
    for (id, params) in [
        ("select.set", json!({"items": [{"type": "edge", "body": body, "point": [40, -30, -10]}]})),
        ("view.pick", json!({"rays": [{"origin": [40, -20, 50], "dir": [0, 0, -1]}]})),
        ("inspect.measure", json!({})),
        ("timeline.rename", json!({"feature": "Round", "name": "Big round"})),
        ("appearance.assign", json!({"bodies": [body], "color": "#ff0000"})),
    ] {
        assert_eq!(step(&mut s, id, params.clone()), 0, "{id} {params}");
    }
    // (g) Saved with its model and opened again: nothing is evaluated.
    let path = std::env::temp_dir().join(format!("solidcraft-each-action-{}.sc", std::process::id()));
    run(&mut s, "file.save", json!({"path": path}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": path}));
    std::fs::remove_file(&path).unwrap();
    assert_eq!(reopened.model.last_recomputed, 0, "taken from the file, not evaluated");
    let hole = json!({"position": [60, -20, 0], "direction": [0, 0, -1], "diameter": 3, "depth": 4, "name": "H6"});
    assert_eq!(step(&mut reopened, "solid.hole", hole), 1, "a feature added after opening is the only one computed");
}

#[test]
fn timeline_move_missing_shell_support_names_the_pick_and_feature() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20, "width":12, "height":10, "name":"Base", "body_name":"Case"}));
    run(&mut s, "solid.shell", json!({"faces":[[5,6,10]], "thickness":2, "name":"Shell"}));
    run(&mut s, "sketch.create", json!({"plane":{"face":[18,6,5]}, "project_edges":false, "name":"Sketch2"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0], "p1":[1,1]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.clone();
    let error = s.execute("timeline.move_many", &json!({"features":["Sketch2"], "position":1})).unwrap_err().to_string();
    assert!(error.contains("breaks Sketch2"), "{error}");
    assert!(error.contains("face `") && error.contains("of Shell on `Case`"), "{error}");
    assert!(error.contains("shell planar face certificate is missing or ambiguous"), "{error}");
    assert_eq!(s.doc, before, "a refused move leaves the design unchanged");
}

/// T-3945: Shell1 removes the bottom cap; its outer top cap is still Extrude1's
/// original support. Sketch2 projects that cap and Extrude2 makes a separate body.
#[test]
fn timeline_move_shell_outer_sketch_before_shell_keeps_support_and_projection() {
    let bytes = include_bytes!("../tests/fixtures/shell-outer-sketch-timeline.sc");
    let doc = solidcraft_io::read_design(bytes).unwrap();
    for (command, params) in [
        ("timeline.move_many", json!({"features":["Sketch2", "Extrude2"], "position":2})),
        ("timeline.reorder_many", json!({"features":["Sketch2", "Extrude2"], "position":2})),
        ("timeline.reorder", json!({"feature":"Shell1", "position":5})),
    ] {
        let mut s = Session::new(doc.clone());
        s.refresh();
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let before = s.doc.clone();
        let shapes = [body_shape(&s, "Body1"), body_shape(&s, "Body2")];
        run(&mut s, command, params);
        assert_eq!(feature_names(&s), ["Sketch1", "Extrude1", "Sketch2", "Extrude2", "Shell1"]);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        same_body_shape(shapes[0], body_shape(&s, "Body1"));
        same_body_shape(shapes[1], body_shape(&s, "Body2"));
        // Rebuild from scratch too, so a warm timeline cache cannot conceal a lost pick.
        let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        cold.refresh();
        assert!(cold.model.results.iter().all(|r| r.error.is_none()), "{:?}", cold.model.results);
        same_body_shape(shapes[0], body_shape(&cold, "Body1"));
        same_body_shape(shapes[1], body_shape(&cold, "Body2"));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc, before);
    }
}

#[cfg(feature = "solidcore")]
/// A face selection follows its boundary when a later hole moves before the round (#25469).
#[test]
fn face_fillet_re_resolves_hole_edges_after_timeline_move() {
    fn design(face: bool, reorder: bool) -> (usize, f64, String) {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 20, "body_name": "Block"}));
        let fillet = if face {
            json!({"faces": [[5, 5, 20]], "body": "Block", "radius": 1, "name": "Round"})
        } else {
            json!({"edges": [[20, 0, 20], [40, 15, 20], [20, 30, 20], [0, 15, 20]],
                   "body": "Block", "radius": 1, "name": "Round"})
        };
        if reorder {
            run(&mut s, "solid.fillet", fillet.clone());
        }
        run(&mut s, "sketch.create", json!({"plane": {"face": [5, 5, 20]}, "name": "Hole Outline"}));
        run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Hole Outline", "distance": -20, "operation": "cut", "name": "Bore"}));
        if reorder {
            let last = s.doc.features.len() - 1;
            run(&mut s, "timeline.reorder", json!({"feature": "Round", "position": last}));
        } else {
            run(&mut s, "solid.fillet", fillet);
        }
        let feature = s.doc.find_feature("Round").unwrap();
        assert!(s.model.result(feature.id).unwrap().error.is_none());
        if face {
            assert!(!feature.face_names.is_empty(), "the face intent has a persistent name");
        }
        let state = s.model.state();
        let body = &state.bodies[0].body;
        (body.record().faces.len(), body.volume_at(1e-3).unwrap(), s.doc.to_json())
    }
    let moved = design(true, true);
    let direct = design(true, false);
    let explicit = design(false, true);
    // The bore rim gains its own toroidal blend; the same feature made after the hole
    // must have identical topology and volume. Explicit outer edges leave that rim sharp.
    assert_eq!(moved.0, direct.0);
    assert!((moved.1 - direct.1).abs() < 1e-6);
    assert!(moved.0 > explicit.0);
    assert!(moved.1 < explicit.1);
    let reopened = solidcraft_doc::Document::from_json(&moved.2).unwrap();
    assert!(!reopened.find_feature("Round").unwrap().kind.face_points().is_empty());
    assert!(solidcraft_doc::Document::from_json(&explicit.2).unwrap().find_feature("Round").unwrap().kind.face_points().is_empty());
}

#[test]
fn face_fillet_keeps_body_identity_with_unrelated_bodies() {
    for explicit in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Block"}));
        run(&mut s, "solid.box", json!({"corner":[100,0,0],"length":10,"width":10,"height":10,"body_name":"Other"}));
        let mut params = json!({"faces":[[5,5,20]],"radius":1,"name":"Round"});
        if explicit {
            params["body"] = json!("Block");
        }
        run(&mut s, "solid.fillet", params);
        let id = s.doc.find_feature("Round").unwrap().id;
        assert!(s.model.result(id).unwrap().error.is_none());
        let state = s.model.state();
        assert_eq!(state.body("Other").unwrap().body.face_count(), 6);
        assert!(state.body("Block").unwrap().body.face_count() > 6);
    }
}

/// The top faces of two boxes and a bottom edge of the first, picked together: the edge does not make
/// the first box the chamfer's only body.
#[test]
fn face_chamfer_on_two_bodies_with_an_edge_of_one() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"A"}));
    run(&mut s, "solid.box", json!({"corner":[40,0,0],"length":20,"width":20,"height":10,"body_name":"B"}));
    run(&mut s, "solid.chamfer", json!({"faces":[[10,10,10],[50,10,10]],"edges":[[10,0,0]],"distance":1}));
    let volume = |name: &str| s.model.state().body(name).unwrap().body.volume_at(1e-3).unwrap();
    // What the bevels round a top take: 400 less the integral of (20 - 2t)^2 over t from 0 to 1.
    let top = 400.0 - (400.0 - 40.0 + 4.0 / 3.0);
    assert!((volume("A") - (4000.0 - top - 10.0)).abs() < 1e-6, "{}", volume("A"));
    assert!((volume("B") - (4000.0 - top)).abs() < 1e-6, "{}", volume("B"));
}

#[cfg(feature = "solidcore")]
/// A chamfer of a picked face follows the face's edges (#43904): a hole moved before it gets its
/// rim chamfered too, also after a new distance and in the reopened design.
#[test]
fn face_chamfer_takes_the_edges_a_hole_adds_to_the_face() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Block"}));
    run(&mut s, "solid.chamfer", json!({"faces":[[5,5,20]],"body":"Block","distance":1,"name":"Bevel"}));
    let volume = |s: &Session| s.model.state().body("Block").unwrap().body.volume_at(1e-3).unwrap();
    // The top's rectangle shrinks by d at each side over the bevel's height d: what is left of that
    // layer is the integral of (40 - 2t)(30 - 2t) from 0 to d.
    let outer = |d: f64| 1200.0 * d - (1200.0 * d - 70.0 * d * d + 4.0 / 3.0 * d * d * d);
    // At the rim of the hole of radius 4, the cone from radius 4 to 4 + d, less the hole.
    let rim = |d: f64| PI * d / 3.0 * (16.0 + 4.0 * (4.0 + d) + (4.0 + d) * (4.0 + d)) - 16.0 * PI * d;
    assert!((volume(&s) - (24000.0 - outer(1.0))).abs() < 1e-6, "{}", volume(&s));
    run(&mut s, "sketch.create", json!({"plane": {"face": [5, 5, 20]}, "name": "Hole Outline"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Hole Outline", "distance": -20, "operation": "cut", "name": "Bore"}));
    let bored = 24000.0 - 320.0 * PI;
    assert!((volume(&s) - (bored - outer(1.0))).abs() < 1e-6, "the hole after the chamfer keeps its sharp rim: {}", volume(&s));
    let last = s.doc.features.len() - 1;
    run(&mut s, "timeline.reorder", json!({"feature": "Bevel", "position": last}));
    assert!((volume(&s) - (bored - outer(1.0) - rim(1.0))).abs() < 1e-6, "the rim is chamfered too: {}", volume(&s));
    run(&mut s, "timeline.edit", json!({"feature": "Bevel", "set": {"distance": "2"}}));
    let want = bored - outer(2.0) - rim(2.0);
    assert!((volume(&s) - want).abs() < 1e-6, "{} against {want}", volume(&s));
    let bevel = s.doc.find_feature("Bevel").unwrap();
    assert!(
        matches!(&bevel.kind, solidcraft_doc::FeatureKind::Chamfer { faces, edges, .. } if faces.len() == 1 && edges.is_empty()),
        "{:?}",
        bevel.kind
    );
    assert!(!bevel.face_names.is_empty(), "the face pick has a persistent name");
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.find_feature("Bevel").unwrap().kind, bevel.kind);
    // Converted to a fillet and back, it keeps the face it was picked by.
    let kept = |s: &Session| {
        let f = s.doc.find_feature("Bevel").unwrap();
        (f.kind.face_points(), f.face_names.clone())
    };
    let was = kept(&s);
    run(&mut s, "solid.convert_blend", json!({"feature": "Bevel", "target": "fillet"}));
    assert_eq!(kept(&s), was);
    assert!(volume(&s) > want, "a round of 2 mm takes less than a chamfer of 2 mm");
    run(&mut s, "solid.convert_blend", json!({"feature": "Bevel", "target": "chamfer"}));
    assert_eq!(kept(&s), was);
    assert!((volume(&s) - want).abs() < 1e-6, "{} against {want}", volume(&s));
}

#[cfg(feature = "solidcore")]
/// A picked face and an edge that is not on it go in one chamfer; an edge that is on it counts once.
/// A pattern repeats what the face gave (#43904).
#[test]
fn face_chamfer_with_edges_and_in_a_pattern() {
    let part = |params: Value| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"A"}));
        run(&mut s, "solid.box", json!({"corner":[100,0,0],"length":20,"width":20,"height":10,"body_name":"B"}));
        run(&mut s, "solid.chamfer", params);
        s
    };
    let volume = |s: &Session, b: &str| s.model.state().body(b).unwrap().body.volume_at(1e-3).unwrap();
    let top = [[10, 0, 10], [20, 10, 10], [10, 20, 10], [0, 10, 10]];
    let picked = part(json!({"faces":[[5,5,10]],"distance":1,"name":"Bevel"}));
    // The integral of (20 - 2t)² over the bevel's height is 400 - 40 + 4/3.
    let want = 4000.0 - 40.0 + 4.0 / 3.0;
    assert!((volume(&picked, "A") - want).abs() < 1e-6, "{}", volume(&picked, "A"));
    assert!((volume(&picked, "B") - 4000.0).abs() < 1e-6, "the other body stays");
    let twice = part(json!({"faces":[[5,5,10]],"edges":[[10,0,10]],"body":"A","distance":1}));
    assert!((volume(&twice, "A") - want).abs() < 1e-6, "{}", volume(&twice, "A"));
    // A bottom edge of its own: a triangle of area 1/2 along 20 mm.
    let more = part(json!({"faces":[[5,5,10]],"edges":[[10,0,0]],"body":"A","distance":1}));
    assert!((volume(&more, "A") - (want - 10.0)).abs() < 1e-6, "{}", volume(&more, "A"));
    for params in [json!({"faces":[[5,5,10]],"distance":1,"name":"Bevel"}), json!({"edges":top,"distance":1,"name":"Bevel"})] {
        let mut s = part(params);
        run(&mut s, "solid.pattern.rectangular", json!({"features":["Bevel"],"dir1":[1,0,0],"count1":2,"spacing1":100}));
        assert!((volume(&s, "B") - want).abs() < 1e-6, "{}", volume(&s, "B"));
    }
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"A"}));
    let e = s.execute("solid.chamfer", &json!({"distance": 1})).unwrap_err().to_string();
    assert!(e.contains("edges"), "neither faces nor edges: {e}");
}

#[test]
fn mixed_face_fillet_replay_keeps_nominal_and_explicit_radii() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Block"}));
    // The explicit edge is also on the face: its own radius wins, once.
    run(
        &mut s,
        "solid.fillet",
        json!({"faces":[[5,5,20]],"edges":[[20,0,20]],
        "edge_radii":[2],"radius":1,"body":"Block","name":"Round","tangent_chain":false}),
    );
    let id = s.doc.find_feature("Round").unwrap().id;
    assert!(s.model.result(id).unwrap().error.is_none());
    let replay = s.model.state().fitted_edges(id).unwrap();
    assert_eq!(replay.len(), 4, "the top face has four boundary edges");
    assert_eq!(replay[0].1, 2.0);
    assert!(replay[1..].iter().all(|(_, r)| *r == 1.0));
}

#[test]
fn timeline_reorder_before_sketch_names_the_sketch_and_tracks_rename() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 8, "body_name": "Plate", "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 8], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "HolePts"}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "p1"}));
    run(&mut s, "sketch.finish", json!({}));
    let pts_id = s.doc.find_feature("HolePts").unwrap().id;
    run(&mut s, "solid.hole", json!({"sketch": "HolePts", "points": ["p1"], "diameter": 5, "name": "Holes"}));
    let holes_id = s.doc.find_feature("Holes").unwrap().id;
    let err = s.execute("timeline.reorder", &json!({"feature": "Holes", "position": 1})).unwrap_err().to_string();
    assert!(err.contains("unknown sketch `HolePts` (it must come earlier in the timeline)"), "{err}");
    assert!(!err.contains(&format!("sketch {pts_id}")), "must not leak raw numeric sketch id: {err}");

    run(&mut s, "timeline.reorder", json!({"feature": "Holes", "position": 1, "allow_errors": true}));
    let err_after = s.model.result(holes_id).unwrap().error.as_deref().unwrap_or_default().to_string();
    assert!(err_after.contains("unknown sketch `HolePts` (it must come earlier in the timeline)"), "{err_after}");

    run(&mut s, "timeline.rename", json!({"feature": "HolePts", "name": "DrillPts"}));
    let err_renamed = s.model.result(holes_id).unwrap().error.as_deref().unwrap_or_default().to_string();
    assert!(err_renamed.contains("unknown sketch `DrillPts` (it must come earlier in the timeline)"), "{err_renamed}");
}

#[test]
fn a_feature_on_a_suppressed_sketch_says_it_is_suppressed() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"name": "Ring", "plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Ring", "distance": 10, "name": "Boss"}));
    let boss = s.doc.find_feature("Boss").unwrap().id;
    let error = |s: &Session| s.model.result(boss).unwrap().error.clone();
    run(&mut s, "timeline.suppress", json!({"feature": "Ring"}));
    assert_eq!(error(&s).as_deref(), Some("unknown sketch `Ring` (it is suppressed)"));
    let why = s.execute("solid.extrude", &json!({"sketch": "Ring", "distance": 3})).unwrap_err().to_string();
    assert!(why.contains("`Ring` (it is suppressed)"), "{why}");
    run(&mut s, "timeline.suppress", json!({"feature": "Ring", "suppressed": false}));
    assert_eq!(error(&s), None);
}

/// `select.set` looks a named body up and an item in the list by hash (#28631): the same reply,
/// error and selection, in the same order, as the old search through every body and every
/// listed item, kept here as the reference.
mod select_set_index {
    use super::super::select_set_probes::{self, Probes};
    use super::*;
    use crate::params::{bad, bool_};

    /// The old `select.set`, counting the bodies and listed items it went through.
    fn old_select_set(s: &mut Session, p: &Value, probes: &mut Probes) -> Result<usize, String> {
        let items = p.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
        if items.len() > super::super::MAX_SELECTION {
            return Err(bad("select.set", "too many items").to_string());
        }
        let mut sel: Vec<Sel> = Vec::new();
        for it in items {
            let one = super::super::selection_item(s, it).map_err(|e| e.to_string())?;
            match &one {
                Sel::Occurrence { path } => {
                    s.occurrence_bodies(path, true).map_err(|e| bad("select.set", e.to_string()).to_string())?;
                }
                other => {
                    if let Some(name) = other.body_name() {
                        let world = s.world_state().map_err(|e| e.to_string())?;
                        let at = world.bodies.iter().position(|b| b.name == name);
                        probes.bodies_visited += at.map_or(world.bodies.len(), |at| at + 1) as u64;
                        if at.is_none() {
                            return Err(bad("select.set", format!("no body `{name}`")).to_string());
                        }
                    }
                }
            }
            if let Sel::Drawing { drawing, object } = &one
                && !s.selectable_in_drawing(*drawing, *object)
            {
                let object = solidcraft_doc::ids::encode(*object);
                return Err(bad("select.set", format!("the drawing open has no selectable object {object}")).to_string());
            }
            sel.push(one);
        }
        if bool_(p, "add").unwrap_or(false) {
            if s.all_bodies_selected() {
                if sel.iter().all(|x| matches!(x, Sel::Body { name } if s.body_visible(name))) {
                    s.refresh_display();
                    return s.selected_count().map_err(|e| e.to_string());
                }
                s.selection = s.selected_items().map_err(|e| e.to_string())?;
            }
        } else {
            s.selection.clear();
        }
        s.selection_all_bodies = false;
        for x in sel {
            let at = s.selection.iter().position(|y| *y == x);
            probes.items_compared += at.map_or(s.selection.len(), |at| at + 1) as u64;
            if at.is_none() {
                s.selection.push(x);
            }
        }
        s.refresh_display();
        Ok(s.selection.len())
    }

    /// Runs the old and the new `select.set` from the same selection and checks they agree to
    /// the bit (`{:?}` tells `-0.0` from `0.0` and shows a NaN); returns their counts.
    fn same(s: &mut Session, p: &Value) -> (Probes, Probes) {
        let before = (s.selection.clone(), s.selection_all_bodies);
        let mut old = Probes::default();
        let want = old_select_set(s, p, &mut old);
        let want_after = format!("{:?}", (&s.selection, s.selection_all_bodies));
        (s.selection, s.selection_all_bodies) = before;
        select_set_probes::take();
        let got = super::super::select_set(s, p).map(|v| v["selected"].as_u64().unwrap() as usize).map_err(|e| e.to_string());
        let new = select_set_probes::take();
        assert_eq!(got, want, "{p}");
        assert_eq!(format!("{:?}", (&s.selection, s.selection_all_bodies)), want_after, "{p}");
        (old, new)
    }

    /// A 10 mm cube patterned `n` × `n`: its bodies' names.
    fn cubes(s: &mut Session, n: usize) -> Vec<String> {
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
        run(
            s,
            "solid.pattern.rectangular",
            json!({"bodies": ["Cube"], "dir1": [1, 0, 0], "count1": n, "spacing1": 20, "dir2": [0, 1, 0], "count2": n, "spacing2": 20}),
        );
        s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect()
    }

    #[test]
    fn select_set_matches_the_old_search_on_random_requests() {
        let mut s = Session::default();
        let names = cubes(&mut s, 6);
        let mut seed = 28_631u64;
        let mut next = |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let coords = [0.0, -0.0, 1.5, -2.25];
        for round in 0..300 {
            let mut items = Vec::new();
            for _ in 0..next(40) {
                let name = names[next(names.len() as u64) as usize].clone();
                let point = [coords[next(4) as usize], coords[next(4) as usize], coords[next(4) as usize]];
                let plane = ["XY", "XZ"][next(2) as usize];
                let missing = format!("Missing {}", next(3));
                let rare = next(25) == 0;
                items.push(match next(9) {
                    0 | 1 => json!({"type": "body", "name": name}),
                    2 => json!({"type": "face", "body": name, "index": next(6), "point": point}),
                    3 => json!({"type": "edge", "body": name, "index": next(12), "point": point}),
                    4 => json!({"type": "vertex", "body": name, "point": point}),
                    5 => json!({"type": "feature", "id": next(4)}),
                    6 => json!({"type": "plane", "name": plane}),
                    7 => json!({"type": "face", "body": "", "index": next(3), "point": point}),
                    _ if rare => json!({"type": "body", "name": missing}),
                    _ => json!({"type": "body", "name": name}),
                });
            }
            if round % 7 == 0 {
                s.selection.clear();
                s.selection_all_bodies = true;
            }
            same(&mut s, &json!({"items": items, "add": next(3) > 0}));
        }
    }

    #[test]
    fn select_set_matches_the_old_search_on_edge_cases() {
        let mut s = Session::default();
        let names = cubes(&mut s, 2);
        let (a, b) = (names[0].as_str(), names[1].as_str());
        let face = |body: &str, z: f64| json!({"type": "face", "body": body, "index": 1, "point": [0.0, z, -0.0]});
        let cases = [
            // Nothing, duplicates within the request, and `0.0` against `-0.0`: one item each.
            json!({"items": []}),
            json!({"items": [{"type": "body", "name": b}, {"type": "body", "name": a}, {"type": "body", "name": b}]}),
            json!({"items": [face(a, 0.0), face(a, -0.0), face(b, 0.0), face(a, 0.0)], "add": true}),
            // Items already listed, added again; a new one goes last.
            json!({"items": [{"type": "body", "name": a}, {"type": "feature", "id": 7}, face(a, -0.0)], "add": true}),
            // A missing body, first or after good ones, ahead of a malformed item: refused, the
            // selection unchanged.
            json!({"items": [{"type": "body", "name": "Missing"}, {"type": "nonsense"}], "add": true}),
            json!({"items": [{"type": "body", "name": a}, face("Missing", 0.0)], "add": true}),
            json!({"items": [{"type": "vertex", "body": "Missing", "point": [0, 0, 0]}]}),
            // A face of no body is not checked.
            json!({"items": [face("", 0.0), face("", -0.0)]}),
            // More than the limit, all of them duplicates.
            json!({"items": vec![json!({"type": "body", "name": a}); super::super::MAX_SELECTION + 1]}),
            json!({"items": vec![json!({"type": "body", "name": a}); super::super::MAX_SELECTION]}),
        ];
        for p in &cases {
            same(&mut s, p);
        }
        // A NaN point is equal to nothing, itself included: listed twice, kept twice, and a new
        // item is still compared with what equals it.
        let nan = Sel::Face { body: a.into(), index: 1, point: Vec3::new(f64::NAN, 0.0, 0.0) };
        s.selection = vec![nan.clone(), Sel::Body { name: b.into() }, nan];
        same(&mut s, &json!({"items": [{"type": "body", "name": b}, face(a, 0.0), {"type": "body", "name": a}], "add": true}));
        assert_eq!(s.selection.len(), 5);
        // Select All's scope: shown bodies added keep it; anything else lists its bodies first.
        for p in [json!({"items": [{"type": "body", "name": a}], "add": true}), json!({"items": [face(a, 0.0)], "add": true})] {
            s.selection.clear();
            s.selection_all_bodies = true;
            same(&mut s, &p);
        }
    }

    /// Listing every body of a 20 × 20 grid, then adding them again: each name is looked up once
    /// and each item compared with the one listed item it equals, where the old search went
    /// through bodies × items and items².
    #[test]
    fn select_set_looks_up_bodies_and_items_instead_of_searching() {
        let mut s = Session::default();
        let names = cubes(&mut s, 20);
        assert_eq!(names.len(), 400);
        let items: Vec<Value> = names.iter().map(|name| json!({"type": "body", "name": name})).collect();
        let mut totals = (Probes::default(), Probes::default());
        for add in [false, true] {
            let (old, new) = same(&mut s, &json!({"items": items, "add": add}));
            let counts = (old.bodies_visited, new.bodies_visited, old.items_compared, new.items_compared);
            println!("select.set add={add}: bodies visited old, new; items compared old, new: {counts:?}");
            totals.0.bodies_visited += old.bodies_visited;
            totals.0.items_compared += old.items_compared;
            totals.1.bodies_visited += new.bodies_visited;
            totals.1.items_compared += new.items_compared;
        }
        assert_eq!(s.selection.len(), 400);
        let (old, new) = totals;
        assert_eq!((old.bodies_visited, old.items_compared), (2 * 80_200, 79_800 + 80_200));
        assert_eq!(new.bodies_visited, 2 * (400 + 400), "the names indexed once per call, one lookup per item");
        assert!(new.items_compared <= 400 + 8, "one listed item per item added again: {}", new.items_compared);
        assert!(old.bodies_visited >= 50 * new.bodies_visited && old.items_compared >= 50 * new.items_compared);
    }
}

/// A plane at `offset` above XY, named `name`: the id of the feature it made.
fn offset_plane(s: &mut Session, offset: u32, name: &str) -> u64 {
    let made = run(s, "construct.plane.offset", json!({"base": "XY", "offset": offset, "name": name}));
    made["feature"].as_u64().unwrap_or_else(|| panic!("no feature id in {made}"))
}

/// After an undo, the next feature takes an id the design never gave, not the undone one's
/// (#28014): a program that follows the design by feature id would take one for the other.
#[test]
fn a_feature_made_after_an_undo_never_takes_the_undone_features_id() {
    let mut s = Session::default();
    let a = offset_plane(&mut s, 10, "A");
    let b = offset_plane(&mut s, 20, "B");
    run(&mut s, "edit.undo", json!({}));
    let c = offset_plane(&mut s, 30, "C");
    assert_ne!(c, b, "C took the id of B, which was undone");
    assert!(a < b && b < c, "ids {a}, {b}, {c}");
}

/// Redo brings an undone feature back with the id it had, and a feature made after the redo
/// still takes a new one (#28014).
#[test]
fn redo_brings_an_undone_feature_back_with_its_id() {
    let mut s = Session::default();
    let a = offset_plane(&mut s, 10, "A");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.feature(a).is_none());
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.find_feature("A").map(|f| f.id), Some(a));
    let b = offset_plane(&mut s, 20, "B");
    assert!(b > a, "ids {a}, {b}");
}

/// #5228: old shell picks numbered the cylindrical wall inside the inner-face name.
/// Today that wall is whole; rolling must not lose the round saved on its foot.
#[test]
fn roll_forward_recovers_a_numbered_inner_wall_fillet() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-25, -25], "p1": [25, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2.5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 8, "direction": "negative", "operation": "cut"}));
    run(&mut s, "solid.shell", json!({"faces": [[15, 15, 10]], "thickness": 0.5}));
    // The pocket liner is disconnected from the outer wall after opening the top.
    let edges = run(&mut s, "model.edges", json!({"body": "Body1 (1)"}));
    assert!(edges["edges"].as_array().unwrap().iter().any(|e| e["name"] == "F5:inner(F4:bottom)|F5:inner(F4:side:c1)"), "{edges}");
    run(&mut s, "solid.fillet", json!({"edges": [[0, 3, 1.5]], "radius": 0.2, "name": "Round"}));
    let before = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    // Emulate the old naming shape, without keeping any reporter document bytes.
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    saved["features"].as_array_mut().unwrap().last_mut().unwrap()["edge_names"] = json!(["F5:inner:F4:bottom|F5:inner:F4:side:c1#2"]);
    let mut s = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    for position in [5, 0, 5] {
        run(&mut s, "timeline.roll_to", json!({"position": position}));
        run(&mut s, "timeline.roll_to_end", json!({}));
        let round = s.doc.find_feature("Round").unwrap();
        assert_eq!(s.model.result(round.id).unwrap().error, None);
        let after = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((after - before).abs() < 1e-6, "{after} != {before}");
    }
}

/// Going back to a checkpoint puts back the design as it was, but not its id counter: a feature
/// or component made after it takes an id nothing in the session had before (#28014).
#[test]
fn going_back_to_a_checkpoint_never_gives_an_id_twice() {
    let mut s = Session::default();
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    let plane = offset_plane(&mut s, 10, "A");
    run(&mut s, "component.create", json!({"name": "K", "parent": 0}));
    let component = s.doc.find_component("K").unwrap();
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    assert!(s.doc.feature(plane).is_none() && s.doc.find_component("K").is_none());
    let later = offset_plane(&mut s, 20, "B");
    run(&mut s, "component.create", json!({"name": "L", "parent": 0}));
    let later_component = s.doc.find_component("L").unwrap();
    for id in [later, later_component] {
        assert!(id != plane && id != component, "id {id} was given before: plane {plane}, component {component}");
    }
}

/// A design gone back to has its own file again, not the one of the design opened since: a save
/// wrote it over that design's file (#42257).
#[test]
fn a_design_gone_back_to_saves_to_its_own_file() {
    let dir = std::env::temp_dir().join(format!("solidcraft-checkpoint-file-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str| dir.join(name).to_string_lossy().to_string();
    let boxed =
        |s: &mut Session, name: &str| run(s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "operation": "new", "body_name": name}));
    let bodies = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let on_disk = |name: &str| {
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": file(name)}));
        bodies(&s)
    };
    // A design saved elsewhere, with work an earlier run left to recover.
    let recovery = dir.join("recovery");
    let mut lost = Session::default();
    boxed(&mut lost, "C");
    run(&mut lost, "file.save_as", json!({"path": file("recovered.sc")}));
    boxed(&mut lost, "C unsaved");
    let mut saver = crate::recovery::Autosaver::new(&recovery, std::time::Duration::ZERO).unwrap();
    assert!(saver.save(&lost).unwrap());
    drop(saver);
    let entry = crate::recovery::orphans(&recovery).pop().unwrap().id;

    for (case, other) in [("new", "new.sc"), ("open", "other.sc"), ("recover", "recovered.sc")] {
        let mut s = Session::default();
        boxed(&mut s, "A");
        run(&mut s, "file.save_as", json!({"path": file("a.sc")}));
        let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
        // The same design saved elsewhere after the checkpoint: that is its file from then on.
        run(&mut s, "file.save_as", json!({"path": file("a2.sc")}));
        let as_saved = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
        match case {
            "new" => {
                run(&mut s, "file.new", json!({}));
                boxed(&mut s, "B");
                run(&mut s, "file.save_as", json!({"path": file(other)}));
            }
            "open" => {
                std::fs::copy(file("new.sc"), file(other)).unwrap();
                run(&mut s, "doc.open", json!({"path": file(other), "read_only": true}));
            }
            _ => drop(run(&mut s, "doc.recover", json!({"dir": recovery, "id": entry}))),
        }
        let held = on_disk(other);
        let before = bodies(&s);
        // Both ways between the two designs: each keeps its own file.
        let there = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
        run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": as_saved, "keep": true}));
        assert_eq!((s.path.clone(), s.read_only, s.is_dirty()), (Some(file("a2.sc")), false, false), "{case}");
        run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": there, "keep": true}));
        assert_eq!((bodies(&s), s.path.clone(), s.read_only), (before, Some(file(other)), case == "open"), "{case}");
        run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
        assert_eq!(bodies(&s), ["A"], "{case}");
        boxed(&mut s, "A later");
        assert!(s.is_dirty(), "{case}");
        run(&mut s, "file.save", json!({}));
        assert_eq!(on_disk(other), held, "{case}: the other design's file is as it was");
        assert_eq!(on_disk("a2.sc"), ["A", "A later"], "{case}");
        assert_eq!(on_disk("a.sc"), ["A"], "{case}");
    }

    // The same design, never left: the file it was saved to after the checkpoint stays its file.
    let mut s = Session::default();
    boxed(&mut s, "A");
    run(&mut s, "file.save_as", json!({"path": file("a.sc")}));
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    run(&mut s, "file.save_as", json!({"path": file("a2.sc")}));
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint, "keep": true}));
    assert_eq!(s.path, Some(file("a2.sc")));
    // Reverted, changed and saved since: it still saves to its file without a warning about it.
    run(&mut s, "file.revert_saved", json!({}));
    boxed(&mut s, "A more");
    run(&mut s, "file.save", json!({}));
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    assert!(s.is_dirty(), "its file holds the box made since");
    run(&mut s, "file.save", json!({}));
    assert_eq!(on_disk("a2.sc"), ["A"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Cancelled, going back to a checkpoint of another design changes nothing: the design that is
/// open keeps its file, its unsaved work and its undo steps, and the checkpoint can still be used.
/// It had the other design's file and steps, so a save wrote over that file (#42257).
#[test]
fn a_cancelled_way_back_leaves_the_open_design_its_file() {
    let dir = std::env::temp_dir().join(format!("solidcraft-cancelled-restore-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str| dir.join(name).to_string_lossy().to_string();
    let boxed =
        |s: &mut Session, name: &str| run(s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "operation": "new", "body_name": name}));
    let on_disk = |name: &str| {
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": file(name)}));
        s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>()
    };
    for keep in [true, false] {
        let mut s = Session::default();
        boxed(&mut s, "A");
        run(&mut s, "file.save_as", json!({"path": file("a.sc"), "linked_bodies": false}));
        let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
        let back = json!({"checkpoint": checkpoint, "keep": keep});
        run(&mut s, "file.new", json!({}));
        boxed(&mut s, "B");
        run(&mut s, "file.save_as", json!({"path": file("b.sc")}));
        boxed(&mut s, "B unsaved");
        let before = (s.document_id.clone(), s.doc.clone(), s.undo.len(), s.redo.len());

        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        progress.cancel();
        let r = solidcraft_doc::progress::watch(progress, || s.execute("edit.restore_checkpoint", &back));
        assert!(matches!(r, Err(EngineError::Cancelled(_))), "{r:?}");
        assert_eq!((s.document_id.clone(), s.doc.clone(), s.undo.len(), s.redo.len()), before, "keep {keep}");
        assert_eq!((s.path.clone(), s.linked_bodies, s.is_dirty()), (Some(file("b.sc")), true, true), "keep {keep}");
        run(&mut s, "edit.undo", json!({}));
        assert!(*s.doc == *s.saved, "keep {keep}: undo takes back this design's last box");
        run(&mut s, "edit.redo", json!({}));
        run(&mut s, "file.save", json!({}));
        assert_eq!((on_disk("a.sc"), on_disk("b.sc")), (vec!["A".into()], vec!["B".into(), "B unsaved".into()]), "keep {keep}");

        run(&mut s, "edit.restore_checkpoint", back);
        assert_eq!((s.path.clone(), s.linked_bodies), (Some(file("a.sc")), false), "keep {keep}: as it was last saved");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// So does its open Form or mode, and it gets none of the other design's.
#[test]
fn a_cancelled_way_back_leaves_the_open_design_its_form_and_mode() {
    let boxed =
        |s: &mut Session, name: &str| run(s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "operation": "new", "body_name": name}));
    let mut wrong = Vec::new();
    for (opens, in_b) in [("form.prototype.create", true), ("form.prototype.create", false), ("assemble.begin", true), ("assemble.begin", false)] {
        let mut s = Session::default();
        boxed(&mut s, "A");
        if !in_b {
            run(&mut s, opens, json!({}));
        }
        let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
        run(&mut s, "file.new", json!({}));
        boxed(&mut s, "B");
        if in_b {
            run(&mut s, opens, json!({}));
        }
        let open = |s: &Session| (s.form_replay_revision(), s.mode.as_ref().map(|m| m.document_id.clone()), s.model.state().bodies.len());
        let before = open(&s);
        assert_eq!(before.0.is_some() || before.1.is_some(), in_b, "{opens}");
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        progress.cancel();
        let back = json!({"checkpoint": checkpoint});
        let r = solidcraft_doc::progress::watch(progress, || s.execute("edit.restore_checkpoint", &back));
        assert!(matches!(r, Err(EngineError::Cancelled(_))), "{r:?}");
        if open(&s) != before {
            wrong.push(format!("{opens}, open in B: {in_b}: {:?} instead of {before:?}", open(&s)));
        }
        run(&mut s, "edit.restore_checkpoint", back);
        assert_eq!(s.form_replay_revision().is_some() || s.mode.is_some(), !in_b, "{opens}: A as it was at the checkpoint");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn redefining_a_ruled_surface_keeps_the_handles_of_its_far_edge() {
    // A sheet lofted straight between two curves, its left side the line from (0, 0, 0) to
    // (0, 2, 25). The strip on it has two handles on its far edge, 6 mm behind the sheet.
    let mut s = Session::default();
    for (plane, name, points) in [("XY", "S1", json!([[0, 0], [8, 6], [22, 3], [32, 0]])), ("Up", "S2", json!([[0, 2], [9, 9], [21, 6], [32, 3]]))] {
        if plane == "Up" {
            run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 25, "name": "Up"}));
        }
        run(&mut s, "sketch.create", json!({"plane": plane, "name": name}));
        run(&mut s, "sketch.spline.control_point", json!({"points": points}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections = json!([{"sketch": "S1", "curves": ["s1"]}, {"sketch": "S2", "curves": ["s1"]}]);
    run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Skin"}));
    let handles = json!([[[8.0, -6.0, 8.0], [8.0, -6.0, 17.0]]]);
    let (left, right) = (json!([0, 1, 12.5]), json!([32, 1.5, 12.5]));
    let strip = json!({"body": "Skin", "edges": [left], "distance": 4, "mode": "normal"});
    let mut shaped = strip.clone();
    shaped["far"] = handles.clone();
    shaped["body_name"] = json!("Strip");
    shaped["name"] = json!("Strip1");
    let id = run(&mut s, "surface.ruled", shaped)["feature"].as_u64().unwrap();
    let area = |s: &Session| s.world_state().unwrap().body("Strip").unwrap().measure().unwrap().area;
    let far = |s: &Session| match &s.doc.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::SurfaceRuled { far, .. } => json!(far),
        other => panic!("{other:?}"),
    };
    let made = area(&s);
    // The area of the same strip made anew, with `far` and `distance` as given.
    let fresh = |s: &Session, distance: f64, far: &Value| {
        let mut s = s.scratch();
        let made =
            run(&mut s, "surface.ruled", json!({"body": "Skin", "edges": [[0, 1, 12.5]], "distance": distance, "far": far, "body_name": "Fresh"}));
        assert!(made["feature"].is_u64(), "{made}");
        s.world_state().unwrap().body("Fresh").unwrap().measure().unwrap().area
    };
    let edit = |s: &mut Session, params: &Value| {
        s.execute("timeline.redefine", &json!({"feature": "Strip1", "command": "surface.ruled", "params": params})).map_err(|e| e.to_string())
    };

    // As the window sends it, picked where it was and elsewhere along the same edge.
    let mut elsewhere = strip.clone();
    elsewhere["edges"] = json!([[0, 0.4, 5]]);
    for params in [&strip, &elsewhere] {
        edit(&mut s, params).unwrap();
        assert_eq!(far(&s), handles, "{params}");
        assert!((area(&s) - made).abs() < 1e-6, "{params}: {made} mm² became {}", area(&s));
    }
    let mut wider = strip.clone();
    wider["distance"] = json!(6);
    edit(&mut s, &wider).unwrap();
    assert_eq!(far(&s), handles, "a new distance keeps them");
    assert!((area(&s) - fresh(&s, 6.0, &handles)).abs() < 1e-6, "6 mm wide with the same handles: {}", area(&s));
    edit(&mut s, &strip).unwrap();

    // On another edge they fit nothing: refused, and the strip is as it was.
    let mut other = strip.clone();
    other["edges"] = json!([right]);
    let refused = edit(&mut s, &other).unwrap_err();
    assert!(refused.contains("handles on its far edge"), "{refused}");
    assert!((area(&s) - made).abs() < 1e-6);
    // `null` takes them away: the strip is the plain one.
    let mut plain = strip.clone();
    plain["far"] = Value::Null;
    edit(&mut s, &plain).unwrap();
    assert_eq!(far(&s), json!([]));
    assert!((area(&s) - fresh(&s, 4.0, &Value::Null)).abs() < 1e-6 && area(&s) < made - 50.0, "{} mm², {made} mm² with them", area(&s));
}

#[test]
fn redefining_an_extrude_keeps_what_its_window_has_no_control_for() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    // What the Extrude and Surface Extrude windows send back on OK.
    let solid = json!({"distance": 4, "taper": 3, "operation": "new"});
    let surface = json!({"distance": 3, "direction": "positive"});
    let mut made = solid.clone();
    made["corner"] = json!("round");
    run(&mut s, "solid.extrude", made);
    let pad = s.doc.features.last().unwrap().id;
    let mut made = surface.clone();
    made["distance2"] = json!(2);
    run(&mut s, "surface.extrude", made);
    let wall = s.doc.features.last().unwrap().id;
    for (id, command, params) in [(pad, "solid.extrude", solid), (wall, "surface.extrude", surface)] {
        let before = s.doc.feature(id).unwrap().kind.clone();
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": command, "params": params}));
        assert_eq!(s.doc.feature(id).unwrap().kind, before, "{command}");
    }
    // In inches the stored lengths are still the same millimetres, and `one_side` is the way
    // `positive` goes.
    let walls = |s: &Session| match &s.doc.feature(wall).unwrap().kind {
        solidcraft_doc::FeatureKind::SurfaceExtrude { extent, .. } => extent.distance2.as_deref().map(str::to_string),
        _ => None,
    };
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "timeline.redefine", json!({"feature": wall, "command": "surface.extrude", "params": {"distance": "3 mm", "direction": "one_side"}}));
    assert_eq!(walls(&s).as_deref(), Some("2 mm"));
}

#[test]
fn redefining_an_auto_extrude_still_cuts_the_part_it_cut() {
    // The root is active and the part is in a component: the cut takes part in every body.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Stock"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [5, 5, 10]}, "project_edges": false}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [5, 5], "corner": [6, 6]}));
    run(&mut s, "sketch.finish", json!({}));
    let params = json!({"distance": -3, "operation": "auto"});
    run(&mut s, "solid.extrude", params.clone());
    let id = s.doc.features.last().unwrap().id;
    let made = s.doc.feature(id).unwrap().kind.clone();
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.extrude", "params": params}));
    assert_eq!(s.doc.feature(id).unwrap().kind, made);
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let volume = state.bodies[0].volume().unwrap();
    assert!((volume - 988.0).abs() < 1e-6, "{volume}");
}

#[test]
fn redefining_a_join_with_another_touching_choice_takes_it() {
    // Two boxes that meet along one edge: separate bodies unless the join says `one_body`.
    let made = |touching: &str| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"corner": [10, 0, 10], "length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": "B"}));
        run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join", "touching": touching, "name": "Join"}));
        s
    };
    let redefined = |from: &str, params: Value| {
        let mut s = made(from);
        run(&mut s, "timeline.redefine", json!({"feature": "Join", "command": "solid.combine", "params": params}));
        s.model.state().bodies.len()
    };
    let join = |touching: &str| json!({"target": "A", "tools": ["B"], "operation": "join", "touching": touching});
    assert_eq!(made("separate").model.state().bodies.len(), 2);
    assert_eq!(made("one_body").model.state().bodies.len(), 1);
    assert_eq!(redefined("separate", join("one_body")), 1);
    assert_eq!(redefined("one_body", join("separate")), 2);
    // An edit that doesn't name it keeps the feature's own.
    assert_eq!(redefined("one_body", json!({"target": "A", "tools": ["B"], "operation": "join"})), 1);
}

/// A Coil's sizing record (#31021) stays only while it still gives the coil: a timeline edit
/// of either given input, the derived one or (for an overall height) the section size leaves the
/// record's height apart from turns times pitch, and the record goes. An edit that keeps them
/// equal (the diameter of a centre-line height) keeps it.
#[test]
fn editing_a_coil_does_not_leave_a_stale_sizing_record() {
    let coil = |s: &mut Session, p: Value| {
        let mut p = p;
        p["body_name"] = json!("Coil");
        run(s, "solid.coil", p);
        s.doc.features.last().unwrap().id
    };
    let sizing_of = |s: &Session, id| match &s.doc.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::Coil { sizing, .. } => sizing.clone(),
        _ => panic!("not a coil"),
    };
    let by_pitch = json!({"diameter": 20, "height": 30, "pitch": 5, "section_size": 2});
    let by_turns = json!({"diameter": 20, "height": 30, "revolutions": 6, "section_size": 2});
    let overall = json!({"diameter": 20, "height": 50, "pitch": 5, "section_size": 2, "height_measure": "overall"});
    for (made, set, kept) in [
        (&by_pitch, json!({"turns": 8}), false),
        (&by_pitch, json!({"pitch": 6}), false),
        (&by_pitch, json!({"diameter": 30}), true),
        (&by_turns, json!({"pitch": 6}), false),
        (&by_turns, json!({"turns": 8}), false),
        (&overall, json!({"section_size": 3}), false),
        (&overall, json!({"diameter": 30}), true),
    ] {
        let mut s = Session::default();
        let id = coil(&mut s, made.clone());
        assert!(sizing_of(&s, id).is_some(), "{made}");
        run(&mut s, "timeline.edit", json!({"feature": id, "set": set}));
        assert_eq!(sizing_of(&s, id).is_some(), kept, "{made} then {set}");
    }
}

/// A linked design's feature keeps the design's bodies as B-rep records. `timeline.inspect` leaves
/// them out, as it leaves out a STEP import's text: in a large assembly they made a reply of
/// hundreds of MB, and the caller got a closed connection instead of the feature.
#[test]
fn inspecting_a_linked_designs_feature_leaves_out_its_records() {
    use solidcraft_doc::FeatureKind;
    let dir = std::env::temp_dir().join(format!("solidcraft-inspect-link-records-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Bracket.sc");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Plate"}));
    run(&mut part, "solid.cylinder", json!({"radius": 4, "height": 30, "body_name": "Pin"}));
    run(&mut part, "file.save", json!({"path": path.to_string_lossy()}));

    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": path.to_string_lossy(), "name": "Bracket"}));
    let f = s.doc.find_feature("Bracket").unwrap();
    assert!(matches!(&f.kind, FeatureKind::Import { records: Some(_), .. }), "the linked design is kept as records");
    let id = f.id;

    let inspected = run(&mut s, "timeline.inspect", json!({"feature": id}));
    let def = &inspected["definition"];
    assert!(def.get("records").is_none(), "the records are left out: {}", def.to_string().len());
    assert!(def["file"].is_string(), "the rest of the definition stays: {def}");
    let omitted: Vec<&str> = inspected["omitted"].as_array().unwrap().iter().filter_map(|o| o["field"].as_str()).collect();
    assert!(omitted.contains(&"records"), "the reply says what it left out: {omitted:?}");
    assert!(inspected.to_string().len() < 16 * 1024, "{inspected}");
    // The design keeps them.
    assert!(matches!(&s.doc.find_feature("Bracket").unwrap().kind, FeatureKind::Import { records: Some(_), .. }));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A linked design's feature also keeps the names the design gives its faces (`link_faces`, one
/// per face of each body) and the threads it carries (`link_threads`). `timeline.inspect` leaves
/// them out with the records: a linked feature of three bodies gave tens of thousands of lines of
/// face names, and a large linked sub-assembly several MB.
#[test]
fn inspecting_a_linked_designs_feature_leaves_out_its_face_names_and_threads() {
    let dir = std::env::temp_dir().join(format!("solidcraft-inspect-link-faces-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Stud.sc");
    let mut part = Session::default();
    run(&mut part, "solid.cylinder", json!({"radius": 3, "height": 10, "body_name": "Stud"}));
    run(&mut part, "solid.thread", json!({"face": [3, 0, 5], "designation": "M6", "length": 5, "from": [3, 0, 0]}));
    run(&mut part, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [20, 0, 0], "body_name": "Plate"}));
    run(&mut part, "file.save", json!({"path": path.to_string_lossy()}));

    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": path.to_string_lossy(), "name": "Stud"}));
    let f = s.doc.find_feature("Stud").unwrap();
    assert!(!f.link_faces.is_empty() && !f.link_threads.is_empty(), "the link keeps face names and threads");
    let id = f.id;

    let inspected = run(&mut s, "timeline.inspect", json!({"feature": id}));
    let def = &inspected["definition"];
    for field in ["link_faces", "link_threads", "records"] {
        assert!(def.get(field).is_none(), "`{field}` is left out: {def}");
    }
    assert!(def["file"].is_string(), "the rest of the definition stays: {def}");
    let omitted: Vec<&str> = inspected["omitted"].as_array().unwrap().iter().filter_map(|o| o["field"].as_str()).collect();
    for field in ["link_faces", "link_threads", "records"] {
        assert!(omitted.contains(&field), "the reply says it left out `{field}`: {omitted:?}");
    }
    // The design keeps them.
    let f = s.doc.find_feature("Stud").unwrap();
    assert!(!f.link_faces.is_empty() && !f.link_threads.is_empty());
    // timeline.edit's unknown-field message does not offer them as fields to set.
    let e = s.execute("timeline.edit", &json!({"feature": id, "set": {"bogus": 1}})).unwrap_err().to_string();
    assert!(e.contains("unknown field `bogus`") && !e.contains("link_faces") && !e.contains("link_threads"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every edit copies the design for its undo step and compares the two. A linked design's face
/// names are shared by those copies, not copied and compared name by name: a sketch line in a
/// design of large linked parts took its time from their face count (#37069).
#[test]
fn a_sketch_edit_shares_a_linked_designs_face_names() {
    let dir = std::env::temp_dir().join(format!("solidcraft-share-link-faces-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Plate.sc");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Plate"}));
    run(&mut part, "file.save", json!({"path": path.to_string_lossy()}));

    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": path.to_string_lossy(), "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let before = s.doc.clone();
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [40, 0]]}));
    assert!(!Arc::ptr_eq(&before, &s.doc), "the line is a new design");
    let names = |doc: &solidcraft_doc::Document| doc.find_feature("Plate").unwrap().link_faces.clone();
    assert_eq!(names(&s.doc).iter().map(Vec::len).sum::<usize>(), 6, "one name for each face of the box");
    assert!(Arc::ptr_eq(&names(&before), &names(&s.doc)), "both designs hold the same names");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A body named while the history is rolled back skips the names the features after the marker give
/// their bodies: it is numbered as a second body of that name is. Rolled forward, the later body
/// keeps its name and the later features that name it, the Fillet and the Join, still act on it.
#[test]
fn a_body_named_with_the_history_rolled_back_skips_the_names_of_later_bodies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "A", "name": "BoxA"}));
    let corner = [30, 0, 0];
    let later = run(
        &mut s,
        "solid.box",
        json!({"length": 20, "width": 20, "height": 10, "corner": corner, "operation": "new_body", "body_name": "B", "name": "BoxB"}),
    )["feature"]
        .as_u64()
        .unwrap();
    run(&mut s, "solid.fillet", json!({"body": "B", "edges": [[50, 10, 10]], "radius": 2, "name": "RoundB"}));
    let volume = |s: &Session, name: &str| solidcraft_kernel::measure(&s.model.state().body(name).unwrap().body).unwrap().volume;
    let before = volume(&s, "B");
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    let added = run(
        &mut s,
        "solid.box",
        json!({"length": 7, "width": 7, "height": 7, "corner": [0, 60, 0], "operation": "new_body", "body_name": "B", "name": "BoxX"}),
    );
    assert_eq!(added["created_bodies"], json!(["B (2)"]), "{added}");
    run(&mut s, "timeline.roll_to_end", json!({}));
    let state = s.model.state();
    assert_eq!(state.body("B").map(|b| b.feature), Some(later), "the body BoxB makes keeps its name");
    assert!(state.body("B (2)").is_some_and(|b| b.feature != later));
    drop(state);
    assert!((volume(&s, "B") - before).abs() < 1e-6, "RoundB still rounds it");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>());
    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let mut reopened = Session::new(solidcraft_io::read_design(&bytes).unwrap());
    reopened.refresh();
    assert!((volume(&reopened, "B") - before).abs() < 1e-6);
}

/// A body `name` of 15 x 10 x 4 mm, 600 mm3, at `x`: 0.774 g in the default material (1.29 g/cm3),
/// 4.71 g in Steel (7.85 g/cm3).
fn small_box(s: &mut Session, name: &str, x: f64) -> Value {
    let size = json!({"length": 15, "width": 10, "height": 4, "corner": [x, 0, 0], "operation": "new", "body_name": name});
    run(s, "solid.box", size)
}

/// The material and the mass `inspect.measure` gives body `name`.
fn weighed(s: &mut Session, name: &str) -> (String, f64) {
    let r = run(s, "inspect.measure", json!({}));
    let body = r["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("no {name}: {r}"));
    (body["material"].as_str().unwrap().to_string(), body["mass_g"].as_f64().unwrap())
}

/// Steel, and left out of the mass.
fn steel_without_mass(s: &mut Session, name: &str) {
    run(s, "material.assign", json!({"bodies": [name], "material": "Steel"}));
    run(s, "body.mass", json!({"body": name, "include": false}));
}

/// The design saved and opened again.
fn reopened(s: &Session) -> Session {
    let mut opened = Session::new(solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap());
    opened.refresh();
    opened
}

/// `Base` and a Steel `Spacer` without mass that a Remove took or a Combine used up, and that
/// feature's id.
fn spacer_gone(used_up: bool) -> (Session, Value) {
    let mut s = Session::default();
    small_box(&mut s, "Base", 0.0);
    small_box(&mut s, "Spacer", 10.0);
    steel_without_mass(&mut s, "Spacer");
    let gone = if used_up {
        run(&mut s, "solid.combine", json!({"target": "Base", "tools": ["Spacer"], "operation": "join"}))
    } else {
        run(&mut s, "solid.remove", json!({"bodies": ["Spacer"]}))
    };
    assert_eq!(gone["removed_bodies"], json!(["Spacer"]), "{gone}");
    (s, gone["feature"].clone())
}

fn assert_no_errors(s: &Session) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>());
}

/// A body that a Remove or a Combine took keeps its material and its mass setting, as it comes
/// back when that feature goes. A new body given its name starts without them: the body that is
/// gone moves aside with its own (#41597), in a saved design opened again too.
#[test]
fn a_new_body_does_not_start_in_the_material_of_a_removed_or_combined_body() {
    for used_up in [false, true] {
        let (mut s, taker) = spacer_gone(used_up);
        let base = weighed(&mut s, "Base");
        let mut opened = reopened(&s);
        for s in [&mut s, &mut opened] {
            let before = serde_json::to_value(&*s.doc).unwrap();
            let made = small_box(s, "Spacer", 60.0);
            assert_eq!(made["created_bodies"], json!(["Spacer"]), "used up {used_up}: {made}");
            let (material, mass) = weighed(s, "Spacer");
            assert!(material == "Default" && (mass - 0.774).abs() < 1e-9, "used up {used_up}: {material}, {mass} g");
            assert_eq!(weighed(s, "Base"), base, "used up {used_up}: the design builds what it did");
            assert_no_errors(s);
            // One undo step.
            run(s, "edit.undo", json!({}));
            assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before, "used up {used_up}");
            run(s, "edit.redo", json!({}));
            assert_eq!(weighed(&mut reopened(s), "Spacer").0, "Default", "used up {used_up}: after a rebuild too");
            // Without the feature that took it, the first body is back as it was.
            run(s, "timeline.delete", json!({"feature": taker}));
            assert_eq!(weighed(s, "Spacer (old)"), ("Steel".to_string(), 0.0), "used up {used_up}");
            assert_eq!(weighed(s, "Spacer").0, "Default", "used up {used_up}");
            assert_no_errors(s);
        }
    }
}

/// While a feature is suppressed the body that is gone can't move aside: the new body takes a
/// numbered name, as one made with the history rolled back does.
#[test]
fn a_new_body_is_numbered_while_the_body_that_is_gone_can_not_move_aside() {
    for used_up in [false, true] {
        let (mut s, taker) = spacer_gone(used_up);
        let other = small_box(&mut s, "Other", 100.0)["feature"].clone();
        run(&mut s, "timeline.suppress", json!({"features": [other], "suppressed": true}));
        let made = small_box(&mut s, "Spacer", 60.0);
        assert_eq!(made["created_bodies"], json!(["Spacer (2)"]), "used up {used_up}");
        assert!(made["warning"].as_str().is_some_and(|w| w.contains("`Spacer (2)`")), "the reply says so: {made}");
        assert_eq!(weighed(&mut s, "Spacer (2)").0, "Default", "used up {used_up}");
        run(&mut s, "timeline.delete", json!({"feature": taker}));
        assert_eq!(weighed(&mut s, "Spacer"), ("Steel".to_string(), 0.0), "used up {used_up}");
    }
}

/// A name that has no room for a number is refused, and the design stays as it was.
#[test]
fn a_new_body_is_refused_when_its_numbered_name_would_be_too_long() {
    let mut s = Session::default();
    let long = "R".repeat(128);
    small_box(&mut s, &long, 0.0);
    steel_without_mass(&mut s, &long);
    run(&mut s, "solid.remove", json!({"bodies": [&long]}));
    let before = s.doc.clone();
    let size = json!({"length": 15, "width": 10, "height": 4, "operation": "new", "body_name": &long});
    let e = s.execute("solid.box", &size).unwrap_err().to_string();
    assert!(e.contains("choose a shorter name"), "{e}");
    assert_eq!(*s.doc, *before);
    // A shorter one is given as asked.
    let fits = "R".repeat(100);
    assert_eq!(small_box(&mut s, &fits, 60.0)["created_bodies"], json!([fits]));
}

/// A script that makes a tool of the same name again and again, gives it a material and joins it
/// goes on working: each step finds the new body by the name it was given.
#[test]
fn a_tool_name_used_again_in_a_loop_names_the_new_body_each_time() {
    let mut s = Session::default();
    small_box(&mut s, "Base", 0.0);
    for k in 1..=3 {
        let x = 15.0 * f64::from(k);
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 15.0, 10]}));
        run(&mut s, "solid.extrude", json!({"sketch": sketch, "distance": 4, "operation": "new", "body_name": "Rib"}));
        assert_eq!(weighed(&mut s, "Rib").0, "Default", "rib {k}");
        run(&mut s, "material.assign", json!({"bodies": ["Rib"], "material": "Steel"}));
        run(&mut s, "solid.combine", json!({"target": "Base", "tools": ["Rib"], "operation": "join"}));
    }
    assert_no_errors(&s);
    // Four boxes of 600 mm3 in a row, 1.29 g/cm3.
    for s in [&mut reopened(&s), &mut s] {
        let (material, mass) = weighed(s, "Base");
        assert!(s.model.state().bodies.len() == 1 && material == "Default" && (mass - 3.096).abs() < 1e-9, "{material}, {mass} g");
    }
}

/// A body renamed to the name of one a Combine used up does not take over its settings either.
#[test]
fn a_body_renamed_to_a_used_up_bodys_name_keeps_its_own_material() {
    for list in [false, true] {
        let (mut s, taker) = spacer_gone(true);
        small_box(&mut s, "New", 60.0);
        let rename = if list { json!({"bodies": ["New"], "name": "Spacer"}) } else { json!({"body": "New", "name": "Spacer"}) };
        run(&mut s, "body.rename", rename);
        let (material, mass) = weighed(&mut s, "Spacer");
        assert!(material == "Default" && (mass - 0.774).abs() < 1e-9, "list {list}: {material}, {mass} g");
        assert_no_errors(&s);
        run(&mut s, "timeline.delete", json!({"feature": taker}));
        assert_eq!(weighed(&mut s, "Spacer (old)"), ("Steel".to_string(), 0.0), "list {list}");
    }
}

/// The body that moved aside has a name no numbering gives: a mirrored copy of the new body does not
/// start in its material.
#[test]
fn a_mirrored_copy_of_the_new_body_does_not_start_in_the_old_ones_material() {
    for used_up in [false, true] {
        let (mut s, _) = spacer_gone(used_up);
        small_box(&mut s, "Spacer", 60.0);
        run(&mut s, "solid.mirror", json!({"bodies": ["Spacer"], "plane": "YZ"}));
        let r = run(&mut s, "inspect.measure", json!({}));
        let bodies = r["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 3, "{r}");
        for body in bodies.iter().filter(|b| b["name"] != "Base") {
            assert!(body["material"] == "Default" && (body["mass_g"].as_f64().unwrap() - 0.774).abs() < 1e-9, "used up {used_up}: {body}");
        }
    }
}

/// Parts on a joint driven past a captured position stay where they are when a body moves aside,
/// for a new body and for a rename: the history is rolled on a copy.
#[test]
fn moving_a_body_aside_leaves_driven_parts_where_they_are() {
    for rename in [true, false] {
        let (mut s, _) = spacer_gone(false);
        for (part, x) in [("A", 200), ("B", 230)] {
            run(&mut s, "component.create", json!({"name": part}));
            let corner = [x, 0, 0];
            run(
                &mut s,
                "solid.box",
                json!({"length": 10, "width": 10, "height": 10, "corner": corner, "operation": "new", "body_name": format!("P{part}")}),
            );
            run(&mut s, "component.activate", json!({"component": 0}));
        }
        let (a, b) = (json!({"occurrence": "B", "face": [235, 5, 10]}), json!({"occurrence": "A", "face": [205, 5, 10]}));
        run(&mut s, "joint.create", json!({"type": "slider", "name": "Rail", "a": a, "b": b}));
        run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 12}));
        run(&mut s, "component.capture_position", json!({}));
        run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 25}));
        let stands = |s: &Session| {
            let values: Vec<_> = s.doc.assembly.joints.iter().map(|j| j.values.clone()).collect();
            (values, s.doc.occurrences.iter().map(|o| o.transform).collect::<Vec<_>>())
        };
        let before = stands(&s);
        if rename {
            small_box(&mut s, "New", 60.0);
            assert_eq!(stands(&s), before);
            run(&mut s, "body.rename", json!({"body": "New", "name": "Spacer"}));
        } else {
            small_box(&mut s, "Spacer", 60.0);
        }
        assert_eq!(stands(&s), before, "rename {rename}");
        assert_eq!(weighed(&mut s, "Spacer").0, "Default", "rename {rename}");
    }
}

/// A saved section on a face of the body that moves aside stays where the design has it, though
/// the face is found again where the history is rolled to.
#[test]
fn moving_a_body_aside_leaves_a_saved_section_where_it_is() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
    small_box(&mut s, "Base", 0.0);
    let size = json!({"length": 15, "width": 10, "height": "h", "corner": [10, 0, 0], "operation": "new", "body_name": "Rib"});
    run(&mut s, "solid.box", size);
    steel_without_mass(&mut s, "Rib");
    for face in 0..6 {
        let follow = json!({"follow": {"body": "Rib", "face": face}, "save": format!("S{face}")});
        run(&mut s, "inspect.section", follow);
    }
    run(&mut s, "solid.combine", json!({"target": "Base", "tools": ["Rib"], "operation": "join"}));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "30 mm"}));
    let planes = |s: &Session| -> Vec<_> { s.doc.saved_sections.iter().flat_map(|x| &x.planes).map(|p| (p.origin, p.normal)).collect() };
    let before = planes(&s);
    assert_eq!(before.len(), 6);
    assert_eq!(small_box(&mut s, "Rib", 60.0)["created_bodies"], json!(["Rib"]));
    assert_eq!(weighed(&mut s, "Rib").0, "Default");
    assert_eq!(planes(&s), before);
}

/// Several bodies renamed at once: they pass over a name whose body can't move aside, and take it
/// where it can.
#[test]
fn several_bodies_renamed_to_a_used_up_bodys_name_keep_their_own_material() {
    for suppressed in [false, true] {
        let (mut s, _) = spacer_gone(true);
        small_box(&mut s, "One", 60.0);
        small_box(&mut s, "Two", 90.0);
        if suppressed {
            let other = small_box(&mut s, "Other", 120.0)["feature"].clone();
            run(&mut s, "timeline.suppress", json!({"features": [other], "suppressed": true}));
        }
        run(&mut s, "body.rename", json!({"bodies": ["One", "Two"], "name": "Spacer"}));
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names, if suppressed { ["Base", "Spacer (2)", "Spacer (3)"] } else { ["Base", "Spacer", "Spacer (2)"] });
        for name in &names[1..] {
            assert_eq!(weighed(&mut s, name).0, "Default", "suppressed {suppressed}: {name}");
        }
    }
}

/// The name of a body that is gone is free where the design keeps nothing for it: a script that
/// uses the name again gets it.
#[test]
fn a_new_body_takes_the_name_of_a_removed_body_with_no_settings() {
    let mut s = Session::default();
    small_box(&mut s, "Spacer", 0.0);
    run(&mut s, "solid.remove", json!({"bodies": ["Spacer"]}));
    assert_eq!(small_box(&mut s, "Spacer", 30.0)["created_bodies"], json!(["Spacer"]));
    // One whose feature is deleted leaves nothing behind (#32941).
    let mut s = Session::default();
    let id = small_box(&mut s, "Spacer", 0.0)["feature"].clone();
    steel_without_mass(&mut s, "Spacer");
    run(&mut s, "timeline.delete", json!({"feature": id}));
    assert_eq!(small_box(&mut s, "Spacer", 30.0)["created_bodies"], json!(["Spacer"]));
    assert_eq!(weighed(&mut s, "Spacer").0, "Default");
}

/// A pasted body and one of an Extrude take the next number after a body that is
/// there, and pass over the number of one that is gone and keeps its material (#41597).
#[test]
fn a_numbered_body_passes_over_the_name_of_a_removed_body_with_a_material() {
    for paste in [true, false] {
        let mut s = Session::default();
        let first = small_box(&mut s, "Pad", 0.0)["feature"].clone();
        small_box(&mut s, "Pad (2)", 30.0);
        steel_without_mass(&mut s, "Pad (2)");
        run(&mut s, "solid.remove", json!({"bodies": ["Pad (2)"]}));
        if paste {
            run(&mut s, "timeline.copy", json!({"features": [first]}));
            run(&mut s, "timeline.paste", json!({"translate": [0, 50, 0]}));
        } else {
            let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [60, 0], "p1": [75, 10]}));
            let extrude = json!({"sketch": sketch, "distance": 4, "operation": "new", "body_name": "Pad"});
            run(&mut s, "solid.extrude", extrude);
        }
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names, ["Pad", "Pad (3)"], "paste {paste}");
        let (material, mass) = weighed(&mut s, "Pad (3)");
        assert!(material == "Default" && (mass - 0.774).abs() < 1e-9, "paste {paste}: {material}, {mass} g");
    }
}

/// A folder of its own for test `test`, and the path of `file` in it.
fn file_in_own_folder(test: &str, file: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("solidcraft-42482-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(file).to_string_lossy().to_string();
    (dir, path)
}

/// Write the small boxes `names` (0.774 g each in the default material), side by side, to `path`.
fn small_boxes_file(command: &str, path: &str, names: &[String]) {
    let mut s = Session::default();
    for (k, name) in names.iter().enumerate() {
        small_box(&mut s, name, 20.0 * k as f64);
    }
    run(&mut s, command, json!({"path": path}));
}

fn live_names(s: &Session) -> Vec<String> {
    s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
}

/// #42482: the same file inserted again after a Remove or a Combine took its body: the new body
/// has the name the file gives it and starts clean, for a STEP and for a mesh file. The first
/// one keeps its material and mass setting for when it comes back.
#[test]
fn a_file_inserted_again_does_not_start_in_the_material_of_its_body_that_is_gone() {
    for (insert, export, file) in [("file.insert_step", "file.export_step", "Clip.step"), ("file.insert_mesh", "file.export_stl", "Clip.stl")] {
        let mesh = insert == "file.insert_mesh";
        let (dir, path) = file_in_own_folder(if mesh { "again-mesh" } else { "again-step" }, file);
        small_boxes_file(export, &path, &["Clip".to_string()]);
        for used_up in [false, true] {
            // A Combine takes no mesh body here.
            if mesh && used_up {
                continue;
            }
            let mut s = Session::default();
            small_box(&mut s, "Base", 0.0);
            assert_eq!(run(&mut s, insert, json!({"path": path}))["created_bodies"], json!(["Clip"]));
            let clean = weighed(&mut s, "Clip");
            assert!(clean.0 == "Default" && (clean.1 - 0.774).abs() < 1e-6, "{file}: {clean:?}");
            steel_without_mass(&mut s, "Clip");
            let gone = if used_up {
                run(&mut s, "solid.combine", json!({"target": "Base", "tools": ["Clip"], "operation": "join"}))
            } else {
                run(&mut s, "solid.remove", json!({"bodies": ["Clip"]}))
            };
            let taker = gone["feature"].clone();
            let before = serde_json::to_value(&*s.doc).unwrap();
            let made = run(&mut s, insert, json!({"path": path}));
            assert_eq!(made["created_bodies"], json!(["Clip"]), "{file}, used up {used_up}: {made}");
            assert_eq!(weighed(&mut s, "Clip"), clean, "{file}, used up {used_up}");
            assert_no_errors(&s);
            // One undo step, and the same after opening the saved design.
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before, "{file}, used up {used_up}");
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(weighed(&mut reopened(&s), "Clip"), clean, "{file}, used up {used_up}: opened again");
            // Without the feature that took it, the first one is back as it was.
            run(&mut s, "timeline.delete", json!({"feature": taker}));
            assert_eq!(weighed(&mut s, "Clip (old)"), ("Steel".to_string(), 0.0), "{file}, used up {used_up}");
            assert_eq!(weighed(&mut s, "Clip"), clean, "{file}, used up {used_up}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// #42482: a body that is gone and can't move aside keeps its name and its settings, and the file's
/// body passes over it: while a feature is suppressed, for a name the file's body gets as a second
/// one, and where a file brings more bodies than are moved for one insert.
#[test]
fn an_inserted_body_passes_over_the_name_of_one_that_is_gone_and_can_not_move_aside() {
    let (dir, path) = file_in_own_folder("over", "Clip.step");
    small_boxes_file("file.export_step", &path, &["Clip".to_string()]);
    let insert = |s: &mut Session, path: &str| run(s, "file.insert_step", json!({"path": path}))["created_bodies"].clone();
    let clean = |s: &mut Session, name: &str| {
        let (material, mass) = weighed(s, name);
        assert!(material == "Default" && (mass - 0.774).abs() < 1e-6, "{name}: {material}, {mass} g");
    };

    let mut s = Session::default();
    insert(&mut s, &path);
    steel_without_mass(&mut s, "Clip");
    let taker = run(&mut s, "solid.remove", json!({"bodies": ["Clip"]}))["feature"].clone();
    let other = small_box(&mut s, "Other", 100.0)["feature"].clone();
    run(&mut s, "timeline.suppress", json!({"features": [other], "suppressed": true}));
    assert_eq!(insert(&mut s, &path), json!(["Clip (2)"]));
    clean(&mut s, "Clip (2)");
    run(&mut s, "timeline.delete", json!({"feature": taker}));
    assert_eq!(weighed(&mut s, "Clip"), ("Steel".to_string(), 0.0));
    clean(&mut s, "Clip (2)");

    let mut s = Session::default();
    insert(&mut s, &path);
    assert_eq!(insert(&mut s, &path), json!(["Clip (2)"]));
    steel_without_mass(&mut s, "Clip (2)");
    run(&mut s, "solid.remove", json!({"bodies": ["Clip (2)"]}));
    assert_eq!(insert(&mut s, &path), json!(["Clip (3)"]));
    clean(&mut s, "Clip");
    clean(&mut s, "Clip (3)");

    let names: Vec<String> = (1..=9).map(|k| format!("Pin {k}")).collect();
    let many = dir.join("Pins.step").to_string_lossy().to_string();
    small_boxes_file("file.export_step", &many, &names);
    let mut s = Session::default();
    assert_eq!(insert(&mut s, &many), json!(names));
    run(&mut s, "material.assign", json!({"bodies": names, "material": "Steel"}));
    run(&mut s, "solid.remove", json!({"bodies": names}));
    insert(&mut s, &many);
    let live = live_names(&s);
    assert_eq!(live, names.iter().map(|n| format!("{n} (2)")).collect::<Vec<_>>());
    for name in &live {
        clean(&mut s, name);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// #42482: an inserted body that got a number is still found by the file's name: when the file
/// changes, Update Links keeps its name and its settings.
#[test]
fn a_numbered_body_of_a_linked_file_keeps_its_settings_when_the_file_changes() {
    for flatten in [false, true] {
        let (dir, path) = file_in_own_folder(if flatten { "linked-flat" } else { "linked" }, "Clip.step");
        small_boxes_file("file.export_step", &path, &["Clip".to_string()]);
        let insert = json!({"path": path, "flatten": flatten});
        let mut s = Session::default();
        run(&mut s, "file.insert_step", insert.clone());
        run(&mut s, "material.assign", json!({"bodies": ["Clip"], "material": "Steel"}));
        run(&mut s, "solid.remove", json!({"bodies": ["Clip"]}));
        let other = small_box(&mut s, "Other", 100.0)["feature"].clone();
        run(&mut s, "timeline.suppress", json!({"features": [other], "suppressed": true}));
        let second = run(&mut s, "file.insert_step", insert);
        assert_eq!(second["created_bodies"], json!(["Clip (2)"]));
        steel_without_mass(&mut s, "Clip (2)");

        small_boxes_file("file.export_step", &path, &["Pin".to_string(), "Clip".to_string()]);
        let updated = run(&mut s, "component.update_links", json!({"component": second["component"]}));
        let mut live = live_names(&s);
        live.sort();
        assert_eq!(live, ["Clip (2)", "Pin"], "flatten {flatten}: {updated}");
        assert_eq!(weighed(&mut s, "Clip (2)"), ("Steel".to_string(), 0.0), "flatten {flatten}: {updated}");
        assert_no_errors(&s);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// #42482: a body whose own feature fails for now is gone too and keeps its settings.
#[test]
fn an_inserted_body_does_not_start_in_the_material_of_one_whose_feature_fails() {
    let (dir, path) = file_in_own_folder("failing", "Clip.step");
    small_boxes_file("file.export_step", &path, &["Clip".to_string()]);
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "4 mm"}));
    let size = json!({"length": 15, "width": 10, "height": "h", "corner": [0, 0, 0], "operation": "new", "body_name": "Clip"});
    run(&mut s, "solid.box", size);
    steel_without_mass(&mut s, "Clip");
    s.doc_mut().set_param("h", "0 mm", None, None).unwrap();
    s.refresh();
    assert!(s.model.results.iter().any(|r| r.error.is_some()) && live_names(&s).is_empty(), "the box fails");
    assert_eq!(run(&mut s, "file.insert_step", json!({"path": path}))["created_bodies"], json!(["Clip (2)"]));
    let clean = |s: &mut Session| {
        let (material, mass) = weighed(s, "Clip (2)");
        assert!(material == "Default" && (mass - 0.774).abs() < 1e-6, "{material}, {mass} g");
    };
    clean(&mut s);
    s.doc_mut().set_param("h", "4 mm", None, None).unwrap();
    s.refresh();
    assert_eq!(weighed(&mut s, "Clip"), ("Steel".to_string(), 0.0));
    clean(&mut s);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// #42482: the alternatives of a configuration table share a body's name and its settings: a file
/// inserted beside a suppressed one still takes both, as a box does.
#[test]
fn a_file_inserted_beside_a_suppressed_one_shares_its_bodys_name_and_material() {
    let (dir, path) = file_in_own_folder("suppressed", "Clip.step");
    small_boxes_file("file.export_step", &path, &["Clip".to_string()]);
    let mut s = Session::default();
    let first = run(&mut s, "file.insert_step", json!({"path": path}))["feature"].clone();
    run(&mut s, "material.assign", json!({"bodies": ["Clip"], "material": "Steel"}));
    run(&mut s, "timeline.suppress", json!({"features": [first], "suppressed": true}));
    assert_eq!(run(&mut s, "file.insert_step", json!({"path": path}))["created_bodies"], json!(["Clip"]));
    assert_eq!(weighed(&mut s, "Clip").0, "Steel");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// #42482: with nothing kept for the body that is gone, the file's body takes its name as before.
#[test]
fn a_file_inserted_again_keeps_its_bodys_name_when_nothing_is_kept_for_it() {
    let (dir, path) = file_in_own_folder("plain", "Clip.step");
    small_boxes_file("file.export_step", &path, &["Clip".to_string()]);
    let mut s = Session::default();
    for _ in 0..2 {
        assert_eq!(run(&mut s, "file.insert_step", json!({"path": path}))["created_bodies"], json!(["Clip"]));
        run(&mut s, "solid.remove", json!({"bodies": ["Clip"]}));
    }
    assert_eq!(live_names(&s), Vec::<String>::new());
    assert_no_errors(&s);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The design the `timeline.compute_all` tests evaluate ahead: a box of length `len` with a boss
/// joined on it and a hole cut through both.
fn compute_all_design() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "len", "expression": "60 mm"}));
    run(&mut s, "solid.box", json!({"length": "len", "width": 20, "height": 10}));
    run(&mut s, "solid.box", json!({"corner": [5, 5, 10], "length": 10, "width": 10, "height": 5, "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"base": [10, 10, -1], "axis": [0, 0, 1], "radius": 2, "height": 20, "operation": "cut"}));
    s
}

/// `timeline.compute_all` evaluated ahead on a copy ([`Session::ahead`]) keeps what it builds
/// from nothing: the run that follows here takes it and builds nothing again, and answers as a
/// rebuild started here does. The copy still builds every feature, taking none of what a command
/// before it in the batch kept.
#[test]
fn compute_all_evaluated_ahead_is_not_built_again_by_the_run_that_follows() {
    let design = compute_all_design;
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let change = ("parameters.change".to_string(), json!({"name": "len", "expression": "70 mm"}));
    let compute_all = ("timeline.compute_all".to_string(), json!({}));
    for batch in [vec![compute_all.clone()], vec![change, compute_all]] {
        // The same batch run here alone, with nothing computed ahead.
        let mut direct = design();
        let want: Vec<Value> = batch.iter().map(|(id, p)| run(&mut direct, id, p.clone())).collect();
        assert!(direct.model.recomputed >= direct.doc.features.len(), "a rebuild here builds every feature");

        let mut s = design();
        let ahead = s.ahead();
        let kept = ahead.kept();
        let evaluated = ahead.evaluate(&batch).unwrap();
        assert!(evaluated.0.recomputed >= s.doc.features.len(), "{batch:?}: the copy builds every feature from nothing");
        s.model.keep(Some(kept));
        let got: Vec<Value> = batch.iter().map(|(id, p)| run(&mut s, id, p.clone())).collect();
        s.model.keep(None);
        assert_eq!(s.model.recomputed, 0, "{batch:?}: the rebuild ahead is taken, nothing is built again");
        assert_eq!(got.last(), want.last(), "{batch:?}: the same answer");
        assert_eq!(s.model.results.len(), direct.model.results.len());
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        assert!((volume(&mut s) - volume(&mut direct)).abs() < 1e-6, "{batch:?}: the same design");
    }
}

/// Each `timeline.compute_all` of a batch evaluated ahead keeps its rebuild in a store of its own
/// (`KeptResults::rebuilt`), and every one of them is charged against the byte budget of the store
/// the batch was handed: what the batch keeps across them stays within that one budget (it held a
/// full budget per rebuild), and the run that follows here builds again what was not kept, with
/// the same answer and design as the batch run here alone.
#[test]
fn compute_alls_in_one_batch_keep_within_one_byte_budget() {
    use solidcraft_doc::KeptResults;
    use std::sync::Arc;
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let change = ("parameters.change".to_string(), json!({"name": "len", "expression": "70 mm"}));
    let compute_all = ("timeline.compute_all".to_string(), json!({}));
    for batch in [vec![compute_all.clone(), compute_all.clone()], vec![change, compute_all.clone(), compute_all.clone(), compute_all]] {
        let rebuilds = batch.iter().filter(|(id, _)| id == "timeline.compute_all").count();
        // The batch evaluated ahead keeping in a store of `budget` bytes, then run here with it.
        let replay = |budget: usize| {
            let mut s = compute_all_design();
            let mut ahead = s.ahead();
            let kept = Arc::new(KeptResults::with_budget(budget));
            ahead.0.model.keep(Some(Arc::clone(&kept)));
            let _evaluated = ahead.evaluate(&batch).unwrap();
            s.model.keep(Some(Arc::clone(&kept)));
            let got: Vec<Value> = batch.iter().map(|(id, p)| run(&mut s, id, p.clone())).collect();
            s.model.keep(None);
            // The store handed in, then the one each rebuild kept in.
            let mut stores = vec![kept];
            for _ in 0..rebuilds {
                let next = stores.last().unwrap().rebuilt();
                stores.push(next);
            }
            let held: Vec<usize> = stores.iter().map(|k| k.bytes()).collect();
            (s, held, stores[0].held_bytes(), got)
        };
        let mut direct = compute_all_design();
        let want: Vec<Value> = batch.iter().map(|(id, p)| run(&mut direct, id, p.clone())).collect();

        // With room for everything, every rebuild keeps all it built and nothing is built again.
        let (whole, held, _, _) = replay(usize::MAX);
        assert_eq!(whole.model.recomputed, 0, "{batch:?}: the last rebuild ahead is taken");
        assert!(held[1..].iter().all(|b| *b > 0), "{batch:?}: every rebuild keeps what it built: {held:?}");
        let all: usize = held.iter().sum();

        // Two thirds of that: no more is kept across the batch's stores, and the run gives the same
        // answer and design.
        let budget = all / 3 * 2;
        let (mut s, held, counted, got) = replay(budget);
        assert!(held.iter().sum::<usize>() <= budget, "{batch:?}: {held:?} kept past one budget of {budget}");
        assert_eq!(held.iter().sum::<usize>(), counted, "{batch:?}: one count for every store");
        assert_eq!(got.last(), want.last(), "{batch:?}: the same answer");
        assert_eq!(s.model.results.len(), direct.model.results.len());
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        assert!((volume(&mut s) - volume(&mut direct)).abs() < 1e-6, "{batch:?}: the same design");
    }
}

/// An error that names another feature takes that feature's new name at once, and keeps it
/// through a later suppress and an undo: the cached result does not bring back the old name.
#[test]
fn timeline_rename_renames_the_feature_in_the_errors_that_name_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Base"}));
    let hole = |s: &mut Session, sketch: &str, height: u32| {
        run(s, "sketch.create", json!({"plane": {"face": [20, 15, height]}, "name": sketch}));
        run(s, "sketch.circle.center", json!({"center": [20, 15], "radius": height / 5}));
        run(s, "sketch.finish", json!({}));
    };
    hole(&mut s, "SkBoss", 10);
    run(&mut s, "solid.extrude", json!({"sketch": "SkBoss", "distance": 10, "operation": "join", "name": "Boss"}));
    hole(&mut s, "SkPocket", 20);
    run(&mut s, "solid.extrude", json!({"sketch": "SkPocket", "distance": -5, "operation": "cut", "name": "Pocket"}));
    let errors = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>();
    let fresh = |s: &Session| {
        let mut f = Session::new((*s.doc).clone());
        f.refresh();
        errors(&f)
    };
    let check = |s: &Session, name: &str| {
        let live = errors(s);
        assert!(live.first().is_some_and(|e| e.contains(name)), "{live:?}");
        assert_eq!(live, fresh(s));
    };
    let suppress = |s: &mut Session, on: bool| {
        let id = s.doc.features.iter().find(|f| f.name == "Boss" || f.name == "Nub").unwrap().id;
        run(s, "timeline.suppress", json!({"feature": id, "suppressed": on}));
    };

    suppress(&mut s, true);
    check(&s, "Boss");
    run(&mut s, "timeline.rename", json!({"feature": "Boss", "name": "Nub"}));
    check(&s, "Nub");
    run(&mut s, "edit.undo", json!({}));
    check(&s, "Boss");

    // Renamed while nothing fails: a suppress afterwards reads the new name too.
    suppress(&mut s, false);
    run(&mut s, "timeline.rename", json!({"feature": "Boss", "name": "Nub"}));
    suppress(&mut s, true);
    check(&s, "Nub");
}

/// Two sketches clash in any letter case when one is made, so a rename refuses the same: it
/// names the sketch that has the name, and a sketch may still change the case of its own name.
#[test]
fn timeline_rename_refuses_a_sketch_name_another_sketch_has_in_another_letter_case() {
    let mut s = Session::default();
    for name in ["Profile A", "Profile B"] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let names = |s: &Session| s.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
    for typed in ["profile a", "PROFILE A", " profile a "] {
        let error = s.execute("timeline.rename", &json!({"feature": "Profile B", "name": typed})).unwrap_err().to_string();
        assert!(error.contains("another feature is called `Profile A`"), "{typed:?}: {error}");
        assert_eq!(names(&s), ["Profile A", "Profile B"], "{typed:?}");
    }
    run(&mut s, "timeline.rename", json!({"feature": "Profile A", "name": "PROFILE A"}));
    assert_eq!(names(&s), ["PROFILE A", "Profile B"]);
}

/// An open sketch renamed while its extrude is suppressed keeps the new name in the states cached
/// for the features after it, so an error built from them names it.
#[test]
fn timeline_rename_renames_the_sketch_in_the_cached_states_after_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Boss"}));
    let drawn = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 10], [0, 10]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [30, 0, 0], "name": "Block"}));
    run(&mut s, "solid.extrude", json!({"sketch": "Boss", "distance": 5, "operation": "new_body", "name": "Pad"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Pad"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Boss"}));
    run(&mut s, "sketch.delete", json!({"entities": [drawn["curves"][0]]}));
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "timeline.rename", json!({"feature": "Boss", "name": "Nub"}));
    run(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"width": "30"}}));
    run(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"width": "20"}}));
    run(&mut s, "timeline.suppress", json!({"feature": "Pad", "suppressed": false}));

    let errors = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>();
    let live = errors(&s);
    assert!(live.first().is_some_and(|e| e.contains("Nub has no closed profiles")), "{live:?}");
    let mut fresh = Session::new((*s.doc).clone());
    fresh.refresh();
    assert_eq!(live, errors(&fresh));
}

/// A sheet metal body keeps the name of the feature that changed it outside its sheet features,
/// for the flat pattern's refusal: a rename of that feature reaches it, at once and after undo.
#[test]
fn timeline_rename_renames_the_feature_in_the_flat_pattern_refusal() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 2.5, "name": "Block"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 20], "p1": [60, 35]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Block", "distance": 10, "operation": "join", "name": "Pad"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [200, 0, 0], "name": "Aside"}));
    let refusal = |s: &mut Session| s.execute("sheet.flat_pattern", &json!({})).unwrap_err().to_string();
    let check = |s: &mut Session, name: &str| {
        let live = refusal(s);
        assert!(live.contains(&format!("can't include {name},")), "{live}");
        let mut fresh = Session::new((*s.doc).clone());
        fresh.refresh();
        assert_eq!(live, refusal(&mut fresh));
    };

    check(&mut s, "Pad");
    run(&mut s, "timeline.rename", json!({"feature": "Pad", "name": "Lug"}));
    check(&mut s, "Lug");
    run(&mut s, "timeline.suppress", json!({"feature": "Aside"}));
    check(&mut s, "Lug");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    check(&mut s, "Pad");

    // Renamed while it is suppressed, so no result shows its name then: the states cached
    // before must not bring the old one back.
    run(&mut s, "timeline.suppress", json!({"feature": "Pad"}));
    run(&mut s, "timeline.rename", json!({"feature": "Pad", "name": "Lug"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Lug", "suppressed": false}));
    check(&mut s, "Lug");
}

/// #32654: `timeline.edit` accepts `center` (and `centre`) on a `BoxFeature`, matching `solid.box`,
/// and refuses an ambiguous `corner` edit on a centred box unless `centred: false` is passed.
#[test]
fn timeline_edit_box_accepts_center_and_guards_centred_corner() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"name": "Foot", "length": 4, "width": 2, "height": 1, "center": [0, 0, 0]}));

    // Exact repro from #32654: editing a centred box via `center` succeeds and keeps it centred.
    run(&mut s, "timeline.edit", json!({"feature": "Foot", "set": {"length": 2, "width": 1.8, "height": 0.4, "center": [5.5, 0, 7.8]}}));
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let m = s.world_state().unwrap().bodies[0].mesh_bounds();
    assert!(near(m.min.x, 4.5) && near(m.max.x, 6.5), "{m:?}");
    assert!(near(m.min.y, -0.9) && near(m.max.y, 0.9), "{m:?}");
    assert!(near(m.min.z, 7.6) && near(m.max.z, 8.0), "{m:?}");

    // Passing `corner` on a centred box without `centred: false` is refused with guidance.
    let err = s.execute("timeline.edit", &json!({"feature": "Foot", "set": {"corner": [1, 2, 3]}})).unwrap_err().to_string();
    assert!(err.contains("centred") && err.contains("center"), "{err}");

    // Passing `corner` AND `center` together is refused.
    let both = s.execute("timeline.edit", &json!({"feature": "Foot", "set": {"corner": [1, 2, 3], "center": [1, 2, 3]}})).unwrap_err().to_string();
    assert!(both.contains("not both"), "{both}");

    // Passing `corner` with `centred: false` switches cleanly to a corner-anchored box.
    run(&mut s, "timeline.edit", json!({"feature": "Foot", "set": {"corner": [10, 20, 30], "centred": false}}));
    let m2 = s.world_state().unwrap().bodies[0].mesh_bounds();
    assert!(near(m2.min.x, 10.0) && near(m2.max.x, 12.0), "{m2:?}");
    assert!(near(m2.min.z, 30.0) && near(m2.max.z, 30.4), "{m2:?}");

    // Passing `centre` on a corner-anchored box switches cleanly back to a centred box.
    run(&mut s, "timeline.edit", json!({"feature": "Foot", "set": {"centre": {"x": 0, "y": 0, "z": 0}}}));
    let m3 = s.world_state().unwrap().bodies[0].mesh_bounds();
    assert!(near(m3.min.x, -1.0) && near(m3.max.x, 1.0), "{m3:?}");
    assert!(near(m3.min.z, -0.2) && near(m3.max.z, 0.2), "{m3:?}");

    // Non-boolean `centred` alongside `center` is rejected instead of being overwritten.
    let bad_flag = s.execute("timeline.edit", &json!({"feature": "Foot", "set": {"center": [0, 0, 0], "centred": "false"}})).unwrap_err().to_string();
    assert!(bad_flag.contains("true or false"), "{bad_flag}");
}

/// Materials, looks and the other records kept by body name go with a deleted body: the next
/// body takes its name and starts without them. Undo brings them back with the body.
#[test]
fn a_new_body_takes_nothing_recorded_for_a_deleted_body() {
    for command in ["timeline.delete", "component.delete"] {
        let mut s = Session::default();
        let component = run(&mut s, "component.create", json!({"name": "K"}))["component"].clone();
        if command == "timeline.delete" {
            run(&mut s, "component.activate", json!({"component": 0}));
        }
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "name": "Old"}));
        run(&mut s, "material.assign", json!({"bodies": ["Body1"], "material": "Steel"}));
        run(&mut s, "body.print_face", json!({"body": "Body1", "point": [0, 0, 5]}));
        run(&mut s, "plastic.manage_rules", json!({"name": "Thin", "thickness": "1.2 mm"}));
        run(&mut s, "plastic.assign_rule", json!({"bodies": ["Body1"], "rule": "Thin"}));
        run(&mut s, "body.collision", json!({"body": "Body1", "shape": "box"}));
        run(&mut s, "body.edge_lines", json!({"bodies": ["Body1"], "show": false}));
        run(&mut s, "config.row", json!({"name": "a"}));
        run(&mut s, "config.column", json!({"material": "Body1"}));
        run(&mut s, "config.column", json!({"appearance": "Body1"}));
        let records = |s: &Session| {
            let d = &s.doc;
            (
                d.materials.len(),
                d.print_faces.len(),
                d.plastic.assigned.len(),
                d.collision_shapes.len(),
                d.edgeless_bodies.len(),
                d.configs.columns.len(),
                d.configs.rows.iter().map(|r| r.cells.len()).sum::<usize>(),
            )
        };
        let before = records(&s);
        assert_eq!(before, (1, 1, 1, 1, 1, 2, 2));
        match command {
            "timeline.delete" => run(&mut s, command, json!({"features": ["Old"]})),
            _ => run(&mut s, command, json!({"component": component})),
        };
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "solid.box", json!({"length": 3, "width": 3, "height": 3, "corner": [20, 0, 0]}));
        assert_eq!(s.model.state().bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Body1"], "{command}");
        assert_eq!(records(&s), (0, 0, 0, 0, 0, 0, 0), "{command}");
        while s.doc.features.iter().all(|f| f.name != "Old") {
            run(&mut s, "edit.undo", json!({}));
        }
        assert_eq!(records(&s), before, "{command}: undo gives the deleted body its records back");
    }
}

/// The same for the piece a join leaves apart (`Body1 (1)`, whose name no feature stores until it
/// is renamed): joined again, the block starts shown and without the old one's records (#40991).
#[test]
fn a_new_piece_of_a_join_takes_nothing_recorded_for_a_deleted_one() {
    let bar = json!({"length": 20, "width": 10, "height": 10, "operation": "new", "name": "Bar", "body_name": "Body1"});
    let block = json!({"length": 8, "width": 10, "height": 10, "corner": [20, 10, 0], "operation": "join", "name": "Second", "targets": ["Body1"]});
    for (command, renamed) in [("timeline.delete", false), ("timeline.delete", true), ("component.delete", false), ("component.delete", true)] {
        let mut s = Session::default();
        let component = run(&mut s, "component.create", json!({"name": "K"}))["component"].clone();
        if command == "timeline.delete" {
            run(&mut s, "component.activate", json!({"component": 0}));
        }
        run(&mut s, "solid.box", bar.clone());
        run(&mut s, "solid.box", block.clone());
        let piece = if renamed { "Stopper" } else { "Body1 (1)" };
        if renamed {
            run(&mut s, "body.rename", json!({"body": "Body1 (1)", "name": piece}));
        }
        run(&mut s, "material.assign", json!({"bodies": [piece], "material": "Steel"}));
        run(&mut s, "body.collision", json!({"body": piece, "shape": "box"}));
        run(&mut s, "body.mass", json!({"body": piece, "include": false}));
        run(&mut s, "config.row", json!({"name": "a"}));
        run(&mut s, "config.column", json!({"material": piece}));
        run(&mut s, "browser.visibility", json!({"items": [piece], "visible": false}));
        let records = |s: &Session| {
            let d = &s.doc;
            (d.materials.len(), d.collision_shapes.len(), d.massless_bodies.len(), d.configs.columns.len(), s.visibility.hidden_bodies.len())
        };
        assert_eq!(records(&s), (1, 1, 1, 1, 1), "{command} {piece}");
        match command {
            "timeline.delete" => run(&mut s, command, json!({"features": ["Second"]})),
            _ => run(&mut s, command, json!({"component": component})),
        };
        assert_eq!(records(&s), (0, 0, 0, 0, 0), "{command} {piece}");
        if command == "component.delete" {
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "solid.box", bar.clone());
        }
        run(&mut s, "solid.box", block.clone());
        assert_eq!(s.model.state().bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Body1", "Body1 (1)"], "{command} {piece}");
        assert!(s.body_visible("Body1 (1)"), "{command} {piece}");
    }
}

/// A piece of a join renamed to the old name of a used-up body keeps its material when that body
/// is deleted (#40991).
#[test]
fn a_renamed_piece_of_a_join_keeps_its_material_when_an_older_body_of_its_name_is_deleted() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "operation": "new", "name": "Bar", "body_name": "Body1"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 2, "width": 2, "height": 2, "corner": [10, 4, 8], "operation": "new", "name": "T", "body_name": "Stopper"}),
    );
    run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Stopper"], "operation": "cut", "name": "Comb"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 8, "width": 10, "height": 10, "corner": [20, 10, 0], "operation": "join", "name": "Second", "targets": ["Body1"]}),
    );
    run(&mut s, "body.rename", json!({"body": "Body1 (1)", "name": "Stopper"}));
    run(&mut s, "material.assign", json!({"bodies": ["Stopper"], "material": "Steel"}));
    run(&mut s, "timeline.delete", json!({"features": ["Comb", "T"]}));
    assert_eq!(s.model.state().bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Body1", "Stopper"]);
    assert_eq!(s.doc.materials.get("Stopper").map(String::as_str), Some("Steel"));
}

/// A comment and a favourite belong to the parameter, not to its name: they go when the feature
/// or sketch that had it is deleted, so the next `d1` starts plain. Undo brings them back.
#[test]
fn a_new_parameter_takes_no_comment_or_favorite_from_a_deleted_one() {
    let first = |s: &mut Session| run(s, "parameters.list", json!({}))["parameters"][0].clone();
    let marks = |p: &Value| (p["name"].as_str().unwrap().to_string(), p["comment"].as_str().unwrap().to_string(), p["favorite"] == true);
    for command in ["timeline.delete", "component.delete"] {
        let mut s = Session::default();
        let component = run(&mut s, "component.create", json!({"name": "K"}))["component"].clone();
        run(&mut s, "solid.box", json!({"name": "Old", "length": 5, "width": 5, "height": 5}));
        run(&mut s, "parameters.comment", json!({"name": "d1", "comment": "lid wall"}));
        run(&mut s, "parameters.favorite", json!({"name": "d1", "favorite": true}));
        match command {
            "timeline.delete" => run(&mut s, command, json!({"features": ["Old"]})),
            _ => run(&mut s, command, json!({"component": component})),
        };
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "solid.box", json!({"name": "New", "length": 3, "width": 3, "height": 3}));
        assert_eq!(marks(&first(&mut s)), ("d1".into(), String::new(), false), "{command}");
        while s.doc.features.iter().all(|f| f.name != "Old") {
            run(&mut s, "edit.undo", json!({}));
        }
        assert_eq!(marks(&first(&mut s)), ("d1".into(), "lid wall".into(), true), "{command}: undo");
    }
    // The same for a sketch dimension, whose parameter is dropped with its sketch.
    let mut s = Session::default();
    let dimensioned = |s: &mut Session, name: &str| {
        run(s, "sketch.create", json!({"plane": "XY", "name": name}));
        let line = run(s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}))["curves"][0].clone();
        run(s, "sketch.dimension", json!({"entities": [line], "value": "10 mm"}));
        run(s, "sketch.finish", json!({}));
    };
    dimensioned(&mut s, "Old");
    run(&mut s, "parameters.favorite", json!({"name": "d1", "favorite": true}));
    run(&mut s, "timeline.delete", json!({"features": ["Old"]}));
    dimensioned(&mut s, "New");
    assert_eq!(marks(&first(&mut s)), ("d1".into(), String::new(), false), "sketch dimension");
}

/// Making a component activates it, and Undo takes that back: the component being worked in is
/// the one it was before the step, not the top of the design. Redo makes the new one active again.
#[test]
fn undoing_and_redoing_a_new_component_keep_the_component_being_worked_in() {
    let active = |s: &Session| (s.active_component, s.active_occurrence_path.clone());
    let mut s = Session::default();
    let root = active(&s);
    run(&mut s, "component.create", json!({"name": "Frame"}));
    let frame = active(&s);
    assert_ne!(frame, root, "a new component is active");
    run(&mut s, "component.create", json!({"name": "Pin"}));
    let pin = active(&s);
    assert_ne!(pin, frame, "the nested component is active");

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(active(&s), frame, "Undo of Pin goes back into Frame, where Pin was made");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(active(&s), pin, "Redo of Pin makes it active again");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(active(&s), root, "Undo of Frame goes back to the top of the design");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(active(&s), frame, "Redo of Frame makes it active again");

    // Whoever moved to another component since is not moved back by the step.
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(active(&s), root, "the component chosen after the step stays");
}

#[test]
fn removing_a_junction_relief_keeps_the_surviving_dimensions_names() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","active":true}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[200,100]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch":"Base"}));
    // Different heights make each pair of segments meet at a junction.
    let mut params = json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
        {"from":0,"to":0.3,"height":"20 mm","relief":{"shape":"rectangular","width":"3 mm","depth":"3 mm"}},
        {"from":0.3,"to":0.7,"height":"15 mm","relief":{"shape":"rectangular","width":"4 mm","depth":"4 mm"}},
        {"from":0.7,"to":1,"height":"20 mm"}]}],"height":"20 mm","angle":"90 deg","name":"Lip"});
    run(&mut s, "sheet.flange", params.clone());
    let names = |s: &Session| {
        let f = s.doc.find_feature("Lip").unwrap();
        f.kind
            .inputs()
            .iter()
            .enumerate()
            .filter(|(_, (label, _, _))| label.starts_with("Segment relief"))
            .map(|(i, _)| f.param_names[i].clone())
            .collect::<Vec<_>>()
    };
    let before = names(&s);
    assert_eq!(before.len(), 4);
    params["edges"][0]["segments"][0].as_object_mut().unwrap().remove("relief");
    run(&mut s, "timeline.redefine", json!({"feature":"Lip","command":"sheet.flange","params":params}));
    assert_eq!(names(&s), before[2..]);
}

#[test]
fn convert_blend_switches_fillet_and_chamfer_in_place_preserving_picks_expressions_and_undo() {
    use solidcraft_doc::{FeatureKind, FilletStyle};

    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "edge_r", "expression": "3 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
    let id_of = |v: Value| v["feature"].as_u64().unwrap();
    let blend_id = id_of(run(
        &mut s,
        "solid.fillet",
        json!({"edges": [[20, 0, 20]], "radius": "edge_r", "body": "Block", "tangent_chain": false, "name": "EdgeTreat"}),
    ));
    let after_id = id_of(run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "body_name": "After"})));
    let block_vol =
        |s: &Session| s.model.state().body("Block").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.0001)).unwrap().measure().volume;
    let fillet_vol = block_vol(&s);
    let expected_fillet_vol = 40.0 * 30.0 * 20.0 - (9.0 - 0.25 * std::f64::consts::PI * 9.0) * 40.0;
    assert!((fillet_vol - expected_fillet_vol).abs() < 1e-2, "fillet_vol={fillet_vol}");

    // Fillet -> Chamfer in place, keeping id, name, position, picks, tangent_chain, and expression.
    let res = run(&mut s, "solid.convert_blend", json!({"feature": "EdgeTreat", "target": "chamfer"}));
    assert_eq!(
        (res["feature"].as_u64(), res["name"].as_str(), res["from"].as_str(), res["to"].as_str()),
        (Some(blend_id), Some("EdgeTreat"), Some("fillet"), Some("chamfer"))
    );
    assert!(res.get("warnings").is_none(), "default fillet converts without warnings: {res}");
    let order: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    assert_eq!(order[1], blend_id, "stays in place before downstream feature");
    assert_eq!(order[2], after_id);
    match &s.doc.feature(blend_id).unwrap().kind {
        FeatureKind::Chamfer { distance, distance2, angle, body, tangent_chain, edges, .. } => {
            assert_eq!(distance.as_str(), "edge_r");
            assert_eq!(*distance2, None);
            assert_eq!(*angle, None);
            assert_eq!(body.as_ref().map(|b| b.0.as_str()), Some("Block"));
            assert!(!tangent_chain);
            assert_eq!(edges.len(), 1);
        }
        other => panic!("expected Chamfer, got {other:?}"),
    }
    let chamfer_vol = block_vol(&s);
    let expected_chamfer_vol = 40.0 * 30.0 * 20.0 - 0.5 * 3.0 * 3.0 * 40.0;
    assert!((chamfer_vol - expected_chamfer_vol).abs() < 1e-2, "chamfer_vol={chamfer_vol}");

    // Undo restores the original Fillet in one step.
    run(&mut s, "edit.undo", json!({}));
    assert!(matches!(&s.doc.feature(blend_id).unwrap().kind, FeatureKind::Fillet { radius, .. } if radius.as_str() == "edge_r"));
    assert!((block_vol(&s) - fillet_vol).abs() < 1e-2);

    // Omitting `target` toggles Fillet -> Chamfer -> Fillet.
    let res2 = run(&mut s, "solid.convert_blend", json!({"feature": blend_id}));
    assert_eq!((res2["from"].as_str(), res2["to"].as_str()), (Some("fillet"), Some("chamfer")));
    let res3 = run(&mut s, "solid.convert_blend", json!({"feature": blend_id}));
    assert_eq!((res3["from"].as_str(), res3["to"].as_str()), (Some("chamfer"), Some("fillet")));
    match &s.doc.feature(blend_id).unwrap().kind {
        FeatureKind::Fillet { radius, body, tangent_chain, style, .. } => {
            assert_eq!(radius.as_str(), "edge_r");
            assert_eq!(body.as_ref().map(|b| b.0.as_str()), Some("Block"));
            assert!(!tangent_chain);
            assert!(matches!(style, FilletStyle::Constant));
        }
        other => panic!("expected Fillet, got {other:?}"),
    }

    // Two-distance Chamfer <-> Two-distance Fillet preserves both distance expressions and flip.
    run(&mut s, "parameters.add", json!({"name": "d_two", "expression": "4 mm"}));
    let two_d = id_of(run(
        &mut s,
        "solid.chamfer",
        json!({"edges": [[20, 30, 20]], "distance": "edge_r", "distance2": "d_two", "flip": true, "body": "Block", "name": "TwoD"}),
    ));
    run(&mut s, "solid.convert_blend", json!({"feature": two_d, "target": "fillet"}));
    match &s.doc.feature(two_d).unwrap().kind {
        FeatureKind::Fillet { radius, style: FilletStyle::TwoDistance { distance2, flip }, .. } => {
            assert_eq!(radius.as_str(), "edge_r");
            assert_eq!(distance2.as_str(), "d_two");
            assert!(*flip);
        }
        other => panic!("expected two-distance Fillet, got {other:?}"),
    }
    run(&mut s, "solid.convert_blend", json!({"feature": two_d, "target": "chamfer"}));
    match &s.doc.feature(two_d).unwrap().kind {
        FeatureKind::Chamfer { distance, distance2, flip, .. } => {
            assert_eq!(distance.as_str(), "edge_r");
            assert_eq!(distance2.as_deref(), Some("d_two"));
            assert!(*flip);
        }
        other => panic!("expected two-distance Chamfer, got {other:?}"),
    }

    // Refusals: already target type, non-blend feature, variable/chord/curvature/per-edge/setback/face fillets, distance-and-angle chamfer.
    let err = s.execute("solid.convert_blend", &json!({"feature": blend_id, "target": "fillet"})).unwrap_err().to_string();
    assert!(err.contains("already a fillet"), "{err}");
    let err = s.execute("solid.convert_blend", &json!({"feature": after_id})).unwrap_err().to_string();
    assert!(err.contains("only Fillet and Chamfer"), "{err}");

    let angled =
        id_of(run(&mut s, "solid.chamfer", json!({"edges": [[65, 0, 10]], "distance": 2, "angle": "30 deg", "body": "After", "name": "Angled"})));
    let err = s.execute("solid.convert_blend", &json!({"feature": angled})).unwrap_err().to_string();
    assert!(err.contains("distance-and-angle"), "{err}");

    let var = id_of(run(
        &mut s,
        "solid.fillet",
        json!({"edges": [[65, 10, 10]], "type": "variable", "radius": 1, "radius2": 2, "start": [60, 10, 10], "body": "After", "name": "Var"}),
    ));
    let err = s.execute("solid.convert_blend", &json!({"feature": var})).unwrap_err().to_string();
    assert!(err.contains("variable-radius"), "{err}");

    let chord_cmd = json!({"edges": [[65, 0, 0]], "type": "chord", "radius": 2, "tangent_chain": false, "body": "After", "name": "ChordF"});
    let chord = id_of(run(&mut s, "solid.fillet", chord_cmd));
    let err = s.execute("solid.convert_blend", &json!({"feature": chord})).unwrap_err().to_string();
    assert!(err.contains("chord-length"), "{err}");

    // Non-default fillet `turn` warns explicitly when converted to chamfer.
    let swept_cmd = json!({"edges": [[65, 10, 0]], "radius": 1, "turn": "swept", "tangent_chain": false, "body": "After", "name": "SweptF"});
    let swept = id_of(run(&mut s, "solid.fillet", swept_cmd));
    let swept_res = run(&mut s, "solid.convert_blend", json!({"feature": swept, "target": "chamfer"}));
    let warnings = swept_res["warnings"].as_array().expect("warning for dropped turn");
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|t| t.contains("swept"))), "{swept_res}");

    // Converting a feature behind the history marker validates the converted blend and restores the marker.
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    assert_eq!(s.doc.marker, Some(1));
    let behind = run(&mut s, "solid.convert_blend", json!({"feature": blend_id, "target": "chamfer"}));
    assert_eq!(behind["to"].as_str(), Some("chamfer"));
    assert_eq!(s.doc.marker, Some(1), "history marker stays where the user put it");
    assert!(matches!(&s.doc.feature(blend_id).unwrap().kind, FeatureKind::Chamfer { .. }));
}

/// A chamfer's second size is a `distance2` or an `angle`, as `solid.chamfer` takes it ("give
/// `distance2` or `angle`, not both"). Edit Feature by command used to take an `angle` for a chamfer
/// that already had a `distance2`, build the distance chamfer and say nothing about the angle. On a
/// 20 x 10 x 10 block, a chamfer of 2 and 1 takes 2 x 1 / 2 x 20 = 20 mm³; of 2 at 60°, 2 x 2 tan 60° / 2 x 20 = 40 √3 mm³.
#[test]
fn editing_a_chamfers_angle_beside_its_second_distance_is_refused_not_ignored() {
    let volume = |s: &Session| solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap().volume;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[10, 0, 10]], "distance": 2, "distance2": 1, "name": "Ch"}));
    let before = volume(&s);
    assert!((before - 1980.0).abs() < 1e-6, "{before}");
    let error = s.execute("timeline.edit", &json!({"feature": "Ch", "set": {"angle": "60 deg"}})).unwrap_err().to_string();
    assert!(error.contains("`distance2` or an `angle`, not both"), "{error}");
    assert!((volume(&s) - before).abs() < 1e-6, "a refused edit changes nothing: {}", volume(&s));
    // Giving the one that is left out as null switches the chamfer to the angle.
    run(&mut s, "timeline.edit", json!({"feature": "Ch", "set": {"distance2": null, "angle": "60 deg"}}));
    let angled = 2000.0 - 40.0 * 3f64.sqrt();
    assert!((volume(&s) - angled).abs() < 1e-6, "{} vs {angled}", volume(&s));
    // And both at once in one edit is refused the same way.
    let error = s.execute("timeline.edit", &json!({"feature": "Ch", "set": {"distance2": "1"}})).unwrap_err().to_string();
    assert!(error.contains("not both"), "{error}");
}

#[test]
fn timeline_edit_names_the_refused_field_and_points_to_redefine() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "center": [0, 0, 10], "name": "Block"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 8, "name": "PLAN_PAROI_INT"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": 4, "depth": 10, "name": "TROUS_D4_x6"}));
    let before = (*s.doc).clone();

    let err = s
        .execute("timeline.edit", &json!({"feature": "TROUS_D4_x6", "set": {"to": {"plane": "PLAN_PAROI_INT"}, "depth": null}}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("set.to") && err.contains("timeline.redefine") && err.contains("array of length 3"), "{err}");
    assert_eq!(*s.doc, before);

    let dotted_err = s.execute("timeline.edit", &json!({"feature": "TROUS_D4_x6", "set": {"to.plane": "PLAN_PAROI_INT"}})).unwrap_err().to_string();
    assert!(dotted_err.contains("set.to") && dotted_err.contains("timeline.redefine"), "{dotted_err}");
    assert_eq!(*s.doc, before);

    // A number for an expression is fine as given: beside the refused field it is not the one named.
    for set in [
        json!({"diameter": 5, "to": {"plane": "PLAN_PAROI_INT"}}),
        json!({"hole": {"type": "counterbore", "cb_diameter": 8, "cb_depth": 4}, "to": 1}),
    ] {
        let err = s.execute("timeline.edit", &json!({"feature": "TROUS_D4_x6", "set": set})).unwrap_err().to_string();
        assert!(err.contains("`set.to`:") && err.contains("timeline.redefine"), "{set}: {err}");
        assert_eq!(*s.doc, before);
    }

    // Switching a tagged nested object with a malformed sibling names `set.hole`, not `set.hole.type`.
    let variant_err = s
        .execute("timeline.edit", &json!({"feature": "TROUS_D4_x6", "set": {"hole": {"type": "counterbore", "cb_diameter": {}, "cb_depth": "4"}}}))
        .unwrap_err()
        .to_string();
    assert!(variant_err.contains("`set.hole`:") && variant_err.contains("timeline.redefine"), "{variant_err}");
    assert_eq!(*s.doc, before);

    // Valid stored-form edits and `timeline.redefine` with `solid.hole`'s `to: {plane}` both succeed.
    run(&mut s, "timeline.edit", json!({"feature": "TROUS_D4_x6", "set": {"depth": "12"}}));
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "TROUS_D4_x6"}))["definition"]["depth"], json!("12"));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "TROUS_D4_x6", "command": "solid.hole", "params": {"position": [0, 0, 20], "diameter": 4, "to": {"plane": "PLAN_PAROI_INT"}}}),
    );
    let def = run(&mut s, "timeline.inspect", json!({"feature": "TROUS_D4_x6"}))["definition"].clone();
    assert!(def["to_ref"].is_object(), "{def}");
}

/// A sketch `Feet` of three rectangles 20 mm wide at x = 0, 40 and 80, and `F`, the extrude of the
/// ones `picks` names by their x.
fn feet(picks: &[i64], names: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Feet"}));
    for x in [0, 40, 80] {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 20, 20]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let mut params = foot_params(picks, names);
    params["name"] = json!("F");
    run(&mut s, "solid.extrude", params);
    s
}

/// The parameters of [`feet`]'s extrude: `picks`, and what `more` adds.
fn foot_params(picks: &[i64], more: Value) -> Value {
    let at: Vec<Value> = picks.iter().map(|x| json!({"point": [x + 10, 10]})).collect();
    let mut params = json!({"sketch": "Feet", "distance": 10, "profiles": at, "operation": "new"});
    for (key, value) in more.as_object().unwrap() {
        params[key.as_str()] = value.clone();
    }
    params
}

fn edit_feet(s: &mut Session, picks: &[i64], more: Value) -> Value {
    run(s, "timeline.redefine", json!({"feature": "F", "command": "solid.extrude", "params": foot_params(picks, more)}))
}

/// Every body by name, with where it starts in x and its material.
fn made_of(s: &Session) -> Vec<(String, i64, String)> {
    let state = s.model.state();
    let row = |b: &solidcraft_doc::ModelBody| {
        (b.name.clone(), b.body.exact_bounds().unwrap().min.x.round() as i64, s.doc.body_material(&b.name).to_string())
    };
    state.bodies.iter().map(row).collect()
}

fn rows(want: &[(&str, i64, &str)]) -> Vec<(String, i64, String)> {
    want.iter().map(|(name, x, material)| (name.to_string(), *x, material.to_string())).collect()
}

/// #42755: a body its feature's edit renames keeps its material, stays hidden and stays selected,
/// however the edit gives the name. A refused edit leaves the selection as it was.
#[test]
fn a_body_renamed_in_its_feature_stays_as_it_was_shown() {
    for names in [json!({"body_name": "Pad"}), json!({"body_names": ["Pad"]})] {
        let mut s = feet(&[0], json!({"body_name": "Foot"}));
        run(&mut s, "material.assign", json!({"bodies": ["Foot"], "material": "Steel"}));
        run(&mut s, "browser.visibility", json!({"items": ["Foot"], "visible": false}));
        run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "Foot"}]}));
        let selected = s.selection.clone();
        let mut refused = foot_params(&[0], names.clone());
        refused["distance"] = json!("no_such_parameter");
        let edit = json!({"feature": "F", "command": "solid.extrude", "params": refused});
        assert!(s.execute("timeline.redefine", &edit).is_err());
        assert_eq!(s.selection, selected, "{names}");
        assert_eq!(s.visibility.hidden_bodies, ["Foot"], "{names}");

        let undo = s.undo.len();
        edit_feet(&mut s, &[0], names.clone());
        assert_eq!(made_of(&s), rows(&[("Pad", 0, "Steel")]), "{names}");
        assert_eq!(s.visibility.hidden_bodies, ["Pad"], "{names}");
        assert_eq!(s.selection.iter().filter_map(Sel::body_name).collect::<Vec<_>>(), ["Pad"], "{names}");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(made_of(&s), rows(&[("Foot", 0, "Steel")]), "{names}");
        assert_eq!(s.visibility.hidden_bodies, ["Foot"], "{names}");
    }
}

/// #42755: the one copy a Mirror makes keeps the material set on it through an edit that renames it.
#[test]
fn a_mirrored_body_renamed_in_its_feature_keeps_its_material() {
    let mut s = feet(&[40], json!({"body_name": "Foot"}));
    let mirror = |name: &str| json!({"bodies": ["Foot"], "plane": "YZ", "body_name": name});
    let mut made = mirror("Twin");
    made["name"] = json!("M");
    run(&mut s, "solid.mirror", made);
    run(&mut s, "material.assign", json!({"bodies": ["Twin"], "material": "Brass"}));
    run(&mut s, "timeline.redefine", json!({"feature": "M", "command": "solid.mirror", "params": mirror("Other foot")}));
    assert_eq!(made_of(&s), rows(&[("Foot", 40, "Default"), ("Other foot", -60, "Brass")]));
}

/// #42755: every body of a feature its edit renames keeps what is its own: by order while the
/// profiles stay, else by its profile. Two can trade names, and it is one undo step.
#[test]
fn bodies_renamed_in_their_feature_keep_their_own_material() {
    let foot = |more: Value| {
        let mut s = feet(&[0, 40], json!({"body_name": "Foot"}));
        run(&mut s, "material.assign", json!({"bodies": ["Foot"], "material": "Steel"}));
        run(&mut s, "material.assign", json!({"bodies": ["Foot (2)"], "material": "Brass"}));
        if let Some(name) = more.as_str() {
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 0, 0], "operation": "new", "body_name": name}));
        }
        s
    };
    let before = rows(&[("Foot", 0, "Steel"), ("Foot (2)", 40, "Brass")]);
    let pad = json!({"body_name": "Pad", "distance": 12});
    let edits: [(&[i64], &Value, &[(&str, i64, &str)]); 5] = [
        (&[0, 40], &pad, &[("Pad", 0, "Steel"), ("Pad (2)", 40, "Brass")]),
        (&[0, 40], &json!({"body_names": ["Foot (2)", "Foot"]}), &[("Foot (2)", 0, "Steel"), ("Foot", 40, "Brass")]),
        (&[40, 0], &pad, &[("Pad", 40, "Brass"), ("Pad (2)", 0, "Steel")]),
        (&[80, 0, 40], &pad, &[("Pad", 80, "Default"), ("Pad (2)", 0, "Steel"), ("Pad (3)", 40, "Brass")]),
        (&[40], &pad, &[("Pad", 40, "Brass")]),
    ];
    for (picks, names, want) in edits {
        let mut s = foot(Value::Null);
        run(&mut s, "browser.visibility", json!({"items": ["Foot (2)"], "visible": false}));
        let undo = s.undo.len();
        let reply = edit_feet(&mut s, picks, names.clone());
        assert_eq!(made_of(&s), rows(want), "{picks:?} {names}");
        assert!(reply.get("note").is_none(), "{reply}");
        let hidden = want.iter().find(|(_, _, material)| *material == "Brass").unwrap().0;
        assert_eq!(s.visibility.hidden_bodies, [hidden], "{picks:?} {names}");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(made_of(&s), before, "{picks:?} {names}");
        assert_eq!(s.visibility.hidden_bodies, ["Foot (2)"], "{picks:?} {names}");
    }
    // A name a later feature's body has is numbered, and the material goes along.
    let mut s = foot(json!("Pad"));
    edit_feet(&mut s, &[0, 40], json!({"body_name": "Pad"}));
    assert_eq!(made_of(&s), rows(&[("Pad (2)", 0, "Steel"), ("Pad (2) (2)", 40, "Brass"), ("Pad", 200, "Default")]));
}

/// #42775: profiles taken out, added or picked in another order leave every body its material, and a new
/// one has none, whether the edit gives the names again or not. It is one undo step.
#[test]
fn bodies_keep_their_material_when_other_profiles_are_picked() {
    type Want<'a> = &'a [(&'a str, i64, &'a str)];
    let keep = json!({});
    let again = json!({"body_name": "Foot"});
    let edits: [(&[i64], &Value, Want); 10] = [
        (&[40, 0], &keep, &[("Foot (2)", 40, "Brass"), ("Foot", 0, "Steel")]),
        (&[40], &keep, &[("Foot (2)", 40, "Brass")]),
        (&[80, 0, 40], &keep, &[("Foot (3)", 80, "Default"), ("Foot", 0, "Steel"), ("Foot (2)", 40, "Brass")]),
        (&[0, 40, 80], &keep, &[("Foot", 0, "Steel"), ("Foot (2)", 40, "Brass"), ("Foot (3)", 80, "Default")]),
        (&[0, 80], &keep, &[("Foot", 0, "Steel"), ("Foot (3)", 80, "Default")]),
        (&[40, 0], &again, &[("Foot", 40, "Brass"), ("Foot (2)", 0, "Steel")]),
        (&[40], &again, &[("Foot", 40, "Brass")]),
        (&[80, 0, 40], &again, &[("Foot", 80, "Default"), ("Foot (2)", 0, "Steel"), ("Foot (3)", 40, "Brass")]),
        (&[0, 40, 80], &again, &[("Foot", 0, "Steel"), ("Foot (2)", 40, "Brass"), ("Foot (3)", 80, "Default")]),
        (&[0, 80], &again, &[("Foot", 0, "Steel"), ("Foot (2)", 80, "Default")]),
    ];
    for (picks, names, want) in edits {
        let mut s = feet(&[0, 40], json!({"body_name": "Foot"}));
        run(&mut s, "material.assign", json!({"bodies": ["Foot"], "material": "Steel"}));
        run(&mut s, "material.assign", json!({"bodies": ["Foot (2)"], "material": "Brass"}));
        let (before, undo) = (made_of(&s), s.undo.len());
        let reply = edit_feet(&mut s, picks, names.clone());
        assert_eq!(made_of(&s), rows(want), "{picks:?} {names}");
        assert!(reply.get("note").is_none(), "{picks:?} {names}: {reply}");
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(made_of(&reopened), rows(want), "{picks:?} {names} reopened");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(made_of(&s), before, "{picks:?} {names} undone");
    }
    // A profile picked again after its body was gone makes a new body, one more in front of a single
    // body too; and so do the names the design counts.
    for (named, first, second, third) in [(json!({"body_name": "Foot"}), "Foot", "Foot (2)", "Foot (3)"), (json!({}), "Body1", "Body2", "Body3")] {
        let mut s = feet(&[0, 40], named);
        run(&mut s, "material.assign", json!({"bodies": [first], "material": "Steel"}));
        edit_feet(&mut s, &[40], json!({}));
        edit_feet(&mut s, &[0, 40], json!({}));
        assert_eq!(made_of(&s), rows(&[(third, 0, "Default"), (second, 40, "Default")]));
    }
    // One body whose profile is taken out for two others is gone: neither of them is it.
    let mut s = feet(&[0], json!({"body_name": "Foot"}));
    run(&mut s, "material.assign", json!({"bodies": ["Foot"], "material": "Steel"}));
    edit_feet(&mut s, &[40, 80], json!({}));
    assert_eq!(made_of(&s), rows(&[("Foot (2)", 40, "Default"), ("Foot (3)", 80, "Default")]));
    // Taking every profile of the sketch and then some of them tells the bodies apart as well.
    let every = |s: &mut Session| {
        let mut params = foot_params(&[], json!({"body_name": "Foot"}));
        params.as_object_mut().unwrap().remove("profiles");
        run(s, "timeline.redefine", json!({"feature": "F", "command": "solid.extrude", "params": params}))
    };
    let mut s = feet(&[0, 40, 80], json!({"body_name": "Foot"}));
    every(&mut s);
    run(&mut s, "material.assign", json!({"bodies": ["Foot (3)"], "material": "Brass"}));
    edit_feet(&mut s, &[80], json!({}));
    assert_eq!(made_of(&s), rows(&[("Foot (3)", 80, "Brass")]));
    // So does going from picked profiles to every one of them, under the same name.
    let mut s = feet(&[40, 0], json!({"body_name": "Foot"}));
    run(&mut s, "material.assign", json!({"bodies": ["Foot"], "material": "Steel"}));
    every(&mut s);
    assert_eq!(made_of(&s), rows(&[("Foot", 0, "Default"), ("Foot (2)", 40, "Steel"), ("Foot (3)", 80, "Default")]));
}

/// #42775: an Extrude of every profile of a sketch on a face takes the drawn ones, not the face's outline
/// around them: its bodies are told apart too when some are picked, or in another order.
#[test]
fn bodies_of_every_profile_on_a_face_keep_their_material_when_some_are_picked() {
    for names in [json!({}), json!({"body_name": "Foot"})] {
        for picks in [&[18, 6][..], &[18][..]] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 5, "operation": "new", "body_name": "Plate"}));
            let sketch = run(&mut s, "sketch.create", json!({"plane": {"face": [50, 20, 5]}, "name": "Feet"}))["sketch"].as_u64().unwrap();
            for x in [2, 14] {
                run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 2], "p1": [x + 8, 10]}));
            }
            run(&mut s, "sketch.finish", json!({}));
            let params = |more: &Value| {
                let mut params = json!({"sketch": "Feet", "distance": 10, "operation": "new"});
                params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
                params
            };
            run(&mut s, "solid.extrude", params(&json!({"name": "F", "body_name": "Foot"})));
            assert!(s.model.state().sketch(sketch).unwrap().profiles.len() > 2, "the face's outline is a profile too");
            run(&mut s, "material.assign", json!({"bodies": ["Foot"], "material": "Steel"}));
            run(&mut s, "material.assign", json!({"bodies": ["Foot (2)"], "material": "Brass"}));
            let mut want = placed(&s);
            if picks.len() == 1 {
                want.retain(|(.., material)| material != "Steel");
            }
            let mut edit = params(&names);
            edit["profiles"] = picks.iter().map(|x| json!({"point": [x, 6]})).collect();
            let reply = run(&mut s, "timeline.redefine", json!({"feature": "F", "command": "solid.extrude", "params": edit}));
            assert_eq!(placed(&s), want, "{picks:?} {names}");
            assert!(reply.get("note").is_none(), "{picks:?} {names}: {reply}");
        }
    }
}

/// #42775: the names go along with the profiles as well where the edit doesn't build the bodies: with the
/// history rolled back to before them, and when the edit is kept though it fails. One that gives names
/// while rolled back says what it leaves behind.
#[test]
fn bodies_keep_their_material_when_the_edit_does_not_build_them() {
    let steel_and_brass = || {
        let mut s = feet(&[0, 40], json!({"body_name": "Foot"}));
        run(&mut s, "material.assign", json!({"bodies": ["Foot"], "material": "Steel"}));
        run(&mut s, "material.assign", json!({"bodies": ["Foot (2)"], "material": "Brass"}));
        s
    };
    let want = rows(&[("Foot (2)", 40, "Brass"), ("Foot", 0, "Steel")]);
    let mut s = steel_and_brass();
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    edit_feet(&mut s, &[40, 0], json!({}));
    run(&mut s, "timeline.roll_to", json!({"position": "end"}));
    assert_eq!(made_of(&s), want, "rolled back");

    let mut s = steel_and_brass();
    s.set_keep_failed_features(true);
    let reply = edit_feet(&mut s, &[40, 0], json!({"distance": 0}));
    assert!(reply["error"].is_string(), "{reply}");
    edit_feet(&mut s, &[40, 0], json!({}));
    assert_eq!(made_of(&s), want, "failed, then mended");

    let mut s = steel_and_brass();
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    let reply = edit_feet(&mut s, &[40, 0], json!({"body_name": "Foot"}));
    let note = reply["note"].as_str().unwrap();
    assert!(note.contains("what was set on `Foot`, `Foot (2)`"), "{note}");
}

/// #42775: the pieces a cut leaves are not its profiles' bodies: picking the same profiles in another
/// order leaves each piece its name and material.
#[test]
fn a_cuts_pieces_keep_their_material_when_its_profiles_are_reordered() {
    let mut s = feet(&[80], json!({"body_name": "Foot"}));
    run(&mut s, "solid.box", json!({"corner": [-10, 5, 20], "length": 100, "width": 10, "height": 10, "operation": "new", "body_name": "Plate"}));
    let cut = |picks: &[i64]| foot_params(picks, json!({"distance": 40, "operation": "cut", "targets": ["Plate"]}));
    let mut params = cut(&[0, 40]);
    params["name"] = json!("C");
    run(&mut s, "solid.extrude", params);
    let pieces: Vec<String> = made_of(&s).into_iter().map(|(name, ..)| name).filter(|name| name != "Foot" && name != "Plate").collect();
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    for (piece, material) in pieces.iter().zip(["Steel", "Brass"]) {
        run(&mut s, "material.assign", json!({"bodies": [piece], "material": material}));
    }
    let before = made_of(&s);
    let reply = run(&mut s, "timeline.redefine", json!({"feature": "C", "command": "solid.extrude", "params": cut(&[40, 0])}));
    assert_eq!(made_of(&s), before);
    assert!(reply.get("note").is_none(), "{reply}");
}

/// #42775: a later step goes on acting on the body it named, and fails when that body's profile is taken out.
#[test]
fn later_steps_stay_on_their_body_when_other_profiles_are_picked() {
    let moved = |names: &Value, picks: &[i64]| {
        let mut s = feet(&[0, 40], json!({"body_name": "Foot"}));
        let step = run(&mut s, "solid.move", json!({"bodies": ["Foot"], "translate": [0, 0, 50]}))["feature"].as_u64().unwrap();
        let reply = edit_feet(&mut s, picks, names.clone());
        let at: Vec<_> = placed(&s).into_iter().map(|(low, ..)| (low[0], low[2])).collect();
        (at, s.model.result(step).unwrap().error.is_some(), reply["note"].as_str().unwrap_or_default().to_string())
    };
    for names in [json!({}), json!({"body_name": "Foot"})] {
        assert_eq!(moved(&names, &[40, 0]), (vec![(0, 50), (40, 0)], false, String::new()), "{names}");
        assert_eq!(moved(&names, &[80, 0, 40]), (vec![(0, 50), (40, 0), (80, 0)], false, String::new()), "{names}");
    }
    assert_eq!(moved(&json!({}), &[40]), (vec![(40, 0)], true, String::new()));
    // An edit that gives the name of the body it takes out to another one: the step goes by the name.
    let (at, failed, note) = moved(&json!({"body_name": "Foot"}), &[40]);
    assert_eq!((at, failed), (vec![(40, 50)], false));
    assert!(note.starts_with("later steps that name `Foot` act on"), "{note}");
    // So does a pipe along an edge of the body, which names it as its path alone.
    let mut s = feet(&[0, 40], json!({"body_name": "Foot"}));
    run(&mut s, "solid.pipe", json!({"path_body": "Foot", "path_edges": [[10, 0, 10]], "diameter": 1, "operation": "new", "body_name": "Tube"}));
    let reply = edit_feet(&mut s, &[40], json!({"body_name": "Foot"}));
    let note = reply["note"].as_str().unwrap_or_default();
    assert!(note.contains("later steps that name `Foot` act on"), "{reply}");
}

/// A plate, x -10 to 110 and 10 thick, with a second one that starts at z = `lid`, cut through at `picks` by
/// squares 20 wide that start at x = 0, 40 and 80, or by the circles inside them. The cut `C` keeps what it
/// removes as `Plug`, `Plug (1)`…
fn plugs(picks: &[i64], round: bool, lid: Option<i64>) -> Session {
    let mut s = Session::default();
    for (name, z) in [("Plate", Some(0)), ("Lid", lid)] {
        let Some(z) = z else { continue };
        let slab = json!({"corner": [-10, -10, z], "length": 120, "width": 40, "height": 10, "operation": "new", "body_name": name});
        run(&mut s, "solid.box", slab);
    }
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Feet"}));
    for x in [0, 40, 80] {
        if round {
            run(&mut s, "sketch.circle.center", json!({"center": [x + 10, 10], "radius": 10}));
        } else {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 20, 20]}));
        }
    }
    run(&mut s, "sketch.finish", json!({}));
    let targets = if lid.is_some() { json!(["Plate", "Lid"]) } else { json!(["Plate"]) };
    let more = json!({"operation": "cut", "targets": targets, "distance": 30, "keep_removed": true, "body_name": "Plug", "name": "C"});
    run(&mut s, "solid.extrude", foot_params(picks, more));
    s
}

/// Edit [`plugs`]'s cut to other picks, and what `more` changes.
fn edit_plugs(s: &mut Session, picks: &[i64], more: Value) -> Value {
    let targets = &s.doc.find_feature("C").unwrap().kind.input_bodies();
    let mut params = foot_params(picks, json!({"operation": "cut", "targets": targets, "distance": 30}));
    params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    run(s, "timeline.redefine", json!({"feature": "C", "command": "solid.extrude", "params": params}))
}

/// The pieces a cut keeps, from the left: name, where it starts in x and its material.
fn kept_of(s: &Session) -> Vec<(String, i64, String)> {
    let mut kept = made_of(s);
    kept.retain(|(name, ..)| name != "Plate" && name != "Lid");
    kept.sort_by_key(|(_, x, _)| *x);
    kept
}

/// #45569: the pieces a Cut keeps of what it removes keep their names and materials when other profiles are
/// picked, also when the edit changes the depth, and a new piece has a name and a material of its own.
#[test]
fn kept_pieces_keep_their_material_when_other_profiles_are_picked() {
    type Want<'a> = &'a [(&'a str, i64, &'a str)];
    let edits: [(&[i64], Want); 7] = [
        (&[40], &[("Plug (1)", 40, "Brass")]),
        (&[0], &[("Plug", 0, "Steel")]),
        (&[40, 0], &[("Plug", 0, "Steel"), ("Plug (1)", 40, "Brass")]),
        (&[0, 40, 80], &[("Plug", 0, "Steel"), ("Plug (1)", 40, "Brass"), ("Plug (2)", 80, "Default")]),
        (&[80, 40], &[("Plug (1)", 40, "Brass"), ("Plug (2)", 80, "Default")]),
        (&[0, 80], &[("Plug", 0, "Steel"), ("Plug (2)", 80, "Default")]),
        // None of the profiles stays: both pieces are gone.
        (&[80], &[("Plug (2)", 80, "Default")]),
    ];
    let start = |round: bool| {
        let mut s = plugs(&[0, 40], round, None);
        run(&mut s, "material.assign", json!({"bodies": ["Plug"], "material": "Steel"}));
        run(&mut s, "material.assign", json!({"bodies": ["Plug (1)"], "material": "Brass"}));
        assert_eq!(kept_of(&s), rows(&[("Plug", 0, "Steel"), ("Plug (1)", 40, "Brass")]));
        s
    };
    for (picks, want) in edits {
        for (round, more) in [(false, json!({})), (true, json!({})), (false, json!({"distance": 6})), (true, json!({"keep_removed": true}))] {
            let mut s = start(round);
            let (before, undo) = (made_of(&s), s.undo.len());
            let reply = edit_plugs(&mut s, picks, more.clone());
            assert_eq!(kept_of(&s), rows(want), "{picks:?} {round} {more}");
            assert!(reply.get("note").is_none(), "{picks:?} {round} {more}: {reply}");
            if more["distance"] == 6 {
                let kept = placed(&s).into_iter().filter(|(low, ..)| low[0] >= 0);
                assert!(kept.map(|(_, volume, _)| volume).all(|volume| volume == 20 * 20 * 6), "{picks:?}");
            }
            let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            assert_eq!(kept_of(&reopened), rows(want), "{picks:?} {round} {more} reopened");
            assert_eq!(s.undo.len(), undo + 1, "one undo step");
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(made_of(&s), before, "{picks:?} {round} {more} undone");
        }
    }
    // With the history rolled back to before the cut, as while its window is open.
    let mut s = start(false);
    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    let reply = edit_plugs(&mut s, &[40], json!({}));
    assert_eq!(reply["rolled_back"], json!(true), "{reply}");
    run(&mut s, "timeline.roll_to", json!({"position": "end"}));
    assert_eq!(kept_of(&s), rows(&[("Plug (1)", 40, "Brass")]), "rolled back");
    // And while the cut is suppressed.
    let mut s = start(false);
    run(&mut s, "timeline.suppress", json!({"feature": "C", "suppressed": true}));
    let reply = edit_plugs(&mut s, &[40], json!({}));
    assert!(reply.get("note").is_none() && s.doc.find_feature("C").unwrap().suppressed, "{reply}");
    run(&mut s, "timeline.suppress", json!({"feature": "C", "suppressed": false}));
    assert_eq!(kept_of(&s), rows(&[("Plug (1)", 40, "Brass")]), "suppressed");
    // A profile picked again after its piece was gone makes a new piece, the last one too.
    for (left, want) in [(0, [("Plug", 0, "Steel"), ("Plug (2)", 40, "Default")]), (40, [("Plug (2)", 0, "Default"), ("Plug (1)", 40, "Brass")])] {
        let mut s = start(false);
        edit_plugs(&mut s, &[left], json!({}));
        edit_plugs(&mut s, &[0, 40], json!({}));
        assert_eq!(kept_of(&s), rows(&want));
    }
}

/// #45569: a profile through two plates gives two pieces, and each keeps its name and material when another
/// profile is taken out or added, also where the plates overlap and the pieces with them.
#[test]
fn every_kept_piece_of_a_profile_through_two_bodies_keeps_its_material() {
    let edits = [(&[40][..], Some(0)), (&[0][..], Some(40)), (&[80, 40, 0][..], None)];
    for (lid, (picks, gone)) in [20, 5].into_iter().flat_map(|lid| edits.map(|edit| (lid, edit))) {
        let mut s = plugs(&[0, 40], false, Some(lid));
        let names: Vec<String> = kept_of(&s).into_iter().map(|(name, ..)| name).collect();
        assert_eq!(names.len(), 4, "{names:?}");
        for (name, material) in names.iter().zip(["Steel", "Brass", "Copper", "Titanium"]) {
            run(&mut s, "material.assign", json!({"bodies": [name], "material": material}));
        }
        let pieces = |s: &Session| {
            let mut pieces = placed(s);
            // The plates start at x = -10; a piece of the third square is new.
            pieces.retain(|(low, ..)| low[0] >= 0 && low[0] < 80);
            pieces
        };
        let named = |s: &Session| {
            let mut named = kept_of(s);
            named.retain(|(_, x, _)| *x < 80);
            named.sort();
            named
        };
        let (mut want, mut names) = (pieces(&s), named(&s));
        want.retain(|(low, ..)| Some(low[0]) != gone);
        names.retain(|(_, x, _)| Some(*x) != gone);
        let reply = edit_plugs(&mut s, picks, json!({}));
        assert_eq!((pieces(&s), named(&s)), (want, names), "{lid} {picks:?}");
        assert!(reply.get("note").is_none(), "{lid} {picks:?}: {reply}");
        let new: Vec<_> = placed(&s).into_iter().filter(|(low, ..)| low[0] == 80).map(|(.., material)| material).collect();
        assert_eq!(new, vec!["Default"; if gone.is_none() { 2 } else { 0 }], "{picks:?}");
    }
}

/// #45569: a later step goes on acting on the kept piece it named, and fails when that piece's profile is
/// taken out.
#[test]
fn later_steps_stay_on_their_kept_piece_when_other_profiles_are_picked() {
    for (moved, picks, want, fails) in [
        ("Plug", &[40][..], vec![(40, 0)], true),
        ("Plug (1)", &[40][..], vec![(40, 50)], false),
        ("Plug", &[0, 40, 80][..], vec![(0, 50), (40, 0), (80, 0)], false),
        ("Plug (1)", &[80, 40][..], vec![(40, 50), (80, 0)], false),
    ] {
        let mut s = plugs(&[0, 40], false, None);
        let step = run(&mut s, "solid.move", json!({"bodies": [moved], "translate": [0, 0, 50]}))["feature"].as_u64().unwrap();
        edit_plugs(&mut s, picks, json!({}));
        let at: Vec<_> = placed(&s).into_iter().filter(|(low, ..)| low[0] >= 0).map(|(low, ..)| (low[0], low[2])).collect();
        assert_eq!(at, want, "{moved} {picks:?}");
        assert_eq!(s.model.result(step).unwrap().error.is_some(), fails, "{moved} {picks:?}");
    }
}

/// #45569: a kept piece can be called as the pieces a cut leaves of its body are. When the edit makes such
/// pieces too, they take the body's material, and a new kept piece doesn't.
#[test]
fn a_new_kept_piece_takes_nothing_from_what_the_cut_leaves_of_its_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 120, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Steel"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Feet"}));
    // A square inside the plate, and two slots across it.
    for (low, high) in [([40, 0], [60, 20]), ([0, -20], [20, 40]), ([80, -20], [100, 40])] {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": low, "p1": high}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let more = json!({"operation": "cut", "targets": ["Plate"], "keep_removed": true, "body_name": "Plate (1)", "name": "C"});
    run(&mut s, "solid.extrude", foot_params(&[40], more));
    run(&mut s, "material.assign", json!({"bodies": ["Plate (1)"], "material": "Brass"}));
    edit_plugs(&mut s, &[40, 0, 80], json!({}));
    let made: Vec<_> = placed(&s).into_iter().map(|(low, _, material)| (low[0], material)).collect();
    let want = [(-10, "Steel"), (0, "Default"), (20, "Steel"), (40, "Brass"), (80, "Default"), (100, "Steel")];
    assert_eq!(made, want.map(|(x, material)| (x, material.to_string())));
}

/// #45569: a kept piece can be called as a piece the cut leaves of another body would be, which the cut names
/// first. The edit makes such a piece, from other profiles or from more of the same one: the kept piece keeps
/// its name all the same, with its material and the step that moves it.
#[test]
fn a_kept_piece_keeps_the_name_a_cut_would_give_what_it_leaves_of_another_body() {
    let at = |points: &[[i64; 2]]| json!({"profiles": points.iter().map(|p| json!({"point": p})).collect::<Vec<_>>()});
    for (profiles, low, volume) in [(at(&[[10, 10], [50, 10]]), [0, 0, 120], 4000), (at(&[[10, 10], [10, -10], [10, 30]]), [0, -10, 120], 8000)] {
        let mut s = Session::default();
        for (name, z, length) in [("Plate", 0, 120), ("Lid", 20, 40)] {
            let slab = json!({"corner": [-10, -10, z], "length": length, "width": 40, "height": 10, "operation": "new", "body_name": name});
            run(&mut s, "solid.box", slab);
        }
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Feet"}));
        // A square inside both, what makes it a slot across them, and a slot across the plate alone.
        for (low, high) in [([0, 0], [20, 20]), ([0, -20], [20, 0]), ([0, 20], [20, 40]), ([40, -20], [60, 40])] {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": low, "p1": high}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let more = json!({"operation": "cut", "targets": ["Plate", "Lid"], "distance": 30, "keep_removed": true, "body_name": "Plug", "name": "C"});
        run(&mut s, "solid.extrude", foot_params(&[0], more));
        let of_the_lid = s.model.state().bodies.last().unwrap().name.clone();
        run(&mut s, "body.rename", json!({"body": of_the_lid, "name": "Plate (1)"}));
        run(&mut s, "material.assign", json!({"bodies": ["Plate (1)"], "material": "Brass"}));
        run(&mut s, "solid.move", json!({"bodies": ["Plate (1)"], "translate": [0, 0, 100]}));
        edit_plugs(&mut s, &[], profiles.clone());
        assert!(made_of(&s).contains(&("Plate (1)".to_string(), 0, "Brass".to_string())), "{profiles}: {:?}", made_of(&s));
        let brass: Vec<_> = placed(&s).into_iter().filter(|(.., material)| material == "Brass").collect();
        assert_eq!(brass, [(low, volume, "Brass".to_string())], "{profiles}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{profiles}: {:?}", s.model.results);
    }
}

/// #45569: where two kept pieces become one, and where the edit gives a name itself, the reply names the
/// pieces whose material stays with the name.
#[test]
fn kept_pieces_an_edit_can_t_tell_apart_are_named_in_its_reply() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 120, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Feet"}));
    for x in [0, 20, 40] {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 20, 20]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let more = json!({"operation": "cut", "targets": ["Plate"], "keep_removed": true, "body_name": "Plug", "name": "C"});
    run(&mut s, "solid.extrude", foot_params(&[0, 40], more));
    assert_eq!(kept_of(&s).len(), 2);
    let reply = edit_plugs(&mut s, &[0, 20, 40], json!({}));
    assert_eq!(kept_of(&s).len(), 1, "one piece of all three");
    let note = reply["note"].as_str().unwrap();
    assert!(note.contains("what was set on `Plug`, `Plug (1)`"), "{note}");

    let mut s = plugs(&[0, 40], false, None);
    let reply = edit_plugs(&mut s, &[40], json!({"body_name": "Plug"}));
    let note = reply["note"].as_str().unwrap();
    assert!(note.contains("what was set on `Plug`, `Plug (1)`"), "{note}");
    // A piece added after the others leaves them as they were.
    let mut s = plugs(&[0], false, None);
    let reply = edit_plugs(&mut s, &[0, 40], json!({"body_name": "Plug"}));
    assert!(reply.get("note").is_none(), "{reply}");
}

/// #42755: where an edit doesn't tell which body is which, none takes another's material, and the
/// reply names the bodies left out.
#[test]
fn bodies_an_edit_can_t_tell_apart_are_named_in_its_reply() {
    let mut s = feet(&[0, 40], json!({"body_name": "Foot"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Others"}));
    for x in [100, 140] {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 20, 20]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let others = s.doc.find_feature("Others").unwrap().id;
    let f = s.doc.find_feature("F").unwrap().id;
    run(&mut s, "timeline.reorder", json!({"feature": others, "before": f}));
    run(&mut s, "material.assign", json!({"bodies": ["Foot", "Foot (2)"], "material": "Steel"}));
    let more = json!({"sketch": "Others", "body_name": "Pad", "profiles": [{"point": [110, 10]}, {"point": [150, 10]}]});
    let reply = edit_feet(&mut s, &[], more);
    assert_eq!(made_of(&s), rows(&[("Pad", 100, "Default"), ("Pad (2)", 140, "Default")]));
    let note = reply["note"].as_str().unwrap();
    assert!(note.contains("`Foot`, `Foot (2)`"), "{note}");
}

/// Where every body is, its volume and its material, whatever it is called.
fn placed(s: &Session) -> Vec<([i64; 3], i64, String)> {
    let state = s.model.state();
    let mut rows: Vec<_> = state
        .bodies
        .iter()
        .map(|b| {
            let low = b.body.exact_bounds().unwrap().min;
            let volume = b.measure().unwrap().volume.round() as i64;
            ([low.x.round() as i64, low.y.round() as i64, low.z.round() as i64], volume, s.doc.body_material(&b.name))
        })
        .collect();
    rows.sort();
    rows
}

/// #43075: when an edit gives bodies other names, or two trade theirs, every later step goes on acting on
/// the body it did, one that uses the body up too. No shape, place or material changes but the names.
#[test]
fn later_steps_follow_the_bodies_an_edit_renames() {
    let plate =
        |z: i64| ("solid.box", json!({"corner": [0, 0, z], "length": 100, "width": 20, "height": 10, "operation": "new", "body_name": "Plate"}));
    let combine = |target: &str, tool: &str, how: &str| ("solid.combine", json!({"target": target, "tools": [tool], "operation": how}));
    let cut = |x: i64, length: i64, z: i64| {
        ("solid.box", json!({"corner": [x, -1, z], "length": length, "width": 22, "height": 12, "operation": "cut", "targets": ["Foot (2)"]}))
    };
    let remove = ("solid.remove", json!({"bodies": ["Foot (2)"], "name": "Gone"}));
    let suppress = |on: bool| ("timeline.suppress", json!({"feature": "Gone", "suppressed": on}));
    let later: [(&str, Vec<(&str, Value)>); 9] = [
        ("remove", vec![remove.clone()]),
        ("remove, suppressed", vec![remove, suppress(true)]),
        ("combine, tool of a cut", vec![plate(-5), combine("Plate", "Foot (2)", "cut")]),
        ("combine, tool of a join", vec![plate(-10), combine("Plate", "Foot (2)", "join")]),
        ("combine, target", vec![plate(5), combine("Foot (2)", "Plate", "cut")]),
        ("move", vec![("solid.move", json!({"bodies": ["Foot (2)"], "translate": [0, 0, 50]}))]),
        ("mirror", vec![("solid.mirror", json!({"bodies": ["Foot (2)"], "plane": {"origin": [0, -5, 0], "normal": [0, 1, 0]}, "body_name": "M"}))]),
        ("cut", vec![cut(0, 100, 5)]),
        ("cut in two", vec![cut(49, 2, -1)]),
    ];
    for (step, commands) in later {
        for (names, first) in [(["Foot (2)", "Foot"], "Foot (2)"), (["A", "B"], "A")] {
            let mut s = feet(&[0, 40], json!({"body_name": "Foot"}));
            run(&mut s, "material.assign", json!({"bodies": ["Foot"], "material": "Steel"}));
            run(&mut s, "material.assign", json!({"bodies": ["Foot (2)"], "material": "Brass"}));
            for (command, params) in &commands {
                run(&mut s, command, params.clone());
            }
            let before = placed(&s);
            let undo = s.undo.len();
            let reply = edit_feet(&mut s, &[0, 40], json!({"body_names": names}));
            let check = |s: &Session, when: &str| {
                let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
                assert!(errors.is_empty(), "{step} {names:?} {when}: {errors:?}");
                assert_eq!(placed(s), before, "{step} {names:?} {when}");
                assert!(made_of(s).contains(&(first.to_string(), 0, "Steel".to_string())), "{step} {names:?} {when}: {:?}", made_of(s));
            };
            check(&s, "edited");
            assert!(reply.get("note").is_none(), "{step} {names:?}: {reply}");
            assert_eq!(s.undo.len(), undo + 1, "one undo step");
            let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            check(&reopened, "reopened");
            if step == "remove, suppressed" {
                run(&mut s, "timeline.suppress", json!({"feature": "Gone", "suppressed": false}));
                assert_eq!(made_of(&s), rows(&[(first, 0, "Steel")]), "{names:?}: the Remove takes its own body when it is on again");
                run(&mut s, "edit.undo", json!({}));
            }
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(placed(&s), before, "{step} {names:?} undone");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{step} {names:?} undone");
        }
    }
}

/// #43075: the only body a feature makes is followed by the Remove that takes it away, too.
#[test]
fn a_remove_follows_the_only_body_of_a_renamed_feature() {
    let mut s = feet(&[0], json!({"body_name": "Foot"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 0, 0], "operation": "new", "body_name": "Other"}));
    let remove = run(&mut s, "solid.remove", json!({"bodies": ["Foot"]}))["feature"].as_u64().unwrap();
    let reply = edit_feet(&mut s, &[0], json!({"body_name": "A", "distance": 12}));
    assert!(reply.get("note").is_none(), "{reply}");
    assert_eq!(s.model.result(remove).unwrap().error, None);
    assert_eq!(made_of(&s), rows(&[("Other", 200, "Default")]));
}

/// #43075: once a Remove took a body away, a later one can have its name. What is set on that one and the
/// steps after it stay with it when an edit renames the first, also with the history rolled back to there.
#[test]
fn a_later_body_of_the_same_name_keeps_the_steps_that_name_it() {
    for (picks, names, taken, made) in [
        (vec![0, 40], json!({"body_names": ["A", "B"]}), "Foot (2)", vec![("A", 0, "Default"), ("B", 40, "Default")]),
        (vec![0], json!({"body_name": "A"}), "Foot", vec![("A", 0, "Default")]),
    ] {
        for rolled_back in [false, true] {
            let mut s = feet(&picks, json!({"body_name": "Foot"}));
            run(&mut s, "solid.remove", json!({"bodies": [taken]}));
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 0, 0], "operation": "new", "body_name": taken}));
            run(&mut s, "material.assign", json!({"bodies": [taken], "material": "Brass"}));
            let moved = run(&mut s, "solid.move", json!({"bodies": [taken], "translate": [0, 0, 50]}))["feature"].as_u64().unwrap();
            if rolled_back {
                run(&mut s, "timeline.roll_to", json!({"position": 2}));
            }
            let reply = edit_feet(&mut s, &picks, names.clone());
            let note = reply["note"].as_str().unwrap();
            assert!(note.starts_with(&format!("what was set on `{taken}` ")), "{note}");
            run(&mut s, "timeline.roll_to", json!({"position": "end"}));
            assert_eq!(s.model.result(moved).unwrap().error, None, "{taken}, rolled back: {rolled_back}");
            let mut want = rows(&made);
            want.extend(rows(&[(taken, 200, "Brass")]));
            assert_eq!(made_of(&s), want, "{taken}, rolled back: {rolled_back}");
            let low = s.model.state().body(taken).unwrap().body.exact_bounds().unwrap().min;
            assert_eq!(low.z.round() as i64, 50, "{taken}, rolled back: {rolled_back}");
        }
    }
}

/// #43075: a later cut can store the name of the body it cuts as its own, from a script. It makes no body of that
/// name, so it and the material follow the body the edit renames.
#[test]
fn a_cut_that_stores_the_name_of_its_target_follows_the_renamed_body() {
    for (picks, names) in [(vec![0], json!({"body_name": "Pad"})), (vec![0, 40], json!({"body_names": ["Pad", "Other"]}))] {
        let mut s = feet(&picks, json!({"body_name": "Foot"}));
        run(&mut s, "material.assign", json!({"bodies": ["Foot"], "material": "Steel"}));
        let slot = json!({"length": 5, "width": 30, "height": 30, "corner": [0, -5, -5], "operation": "cut", "targets": ["Foot"], "body_name": "Foot", "name": "Slot"});
        run(&mut s, "solid.box", slot);
        assert_eq!(s.doc.find_feature("Slot").unwrap().body_names, ["Foot"]);
        let before = placed(&s);
        assert_eq!(before[0], ([5, 0, 0], 3000, "Steel".to_string()), "cut");
        let reply = edit_feet(&mut s, &picks, names.clone());
        assert!(reply.get("note").is_none(), "{names}: {reply}");
        assert_eq!(placed(&s), before, "{names}");
        assert_eq!(made_of(&s)[0], ("Pad".to_string(), 5, "Steel".to_string()), "{names}");
        assert_eq!(s.doc.find_feature("Slot").unwrap().participants, ["Pad"], "{names}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{names}");
    }
}

/// #42755: a pattern's renamed copies keep the material set on them.
#[test]
fn copies_renamed_in_their_pattern_keep_their_own_material() {
    for (names, want) in [
        (json!({"body_name": "New"}), [("Foot", 0, "Default"), ("New", 30, "Steel"), ("Foot (2)", 60, "Brass")]),
        (json!({"body_names": ["One", "Two"]}), [("Foot", 0, "Default"), ("One", 30, "Steel"), ("Two", 60, "Brass")]),
    ] {
        let mut s = feet(&[0], json!({"body_name": "Foot"}));
        let mut params = json!({"bodies": ["Foot"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30, "name": "P", "body_name": "Copy"});
        run(&mut s, "solid.pattern.rectangular", params.clone());
        run(&mut s, "material.assign", json!({"bodies": ["Copy"], "material": "Steel"}));
        run(&mut s, "material.assign", json!({"bodies": ["Foot (2)"], "material": "Brass"}));
        let given = params.as_object_mut().unwrap();
        given.retain(|key, _| key != "name" && key != "body_name");
        given.extend(names.as_object().unwrap().clone());
        run(&mut s, "timeline.redefine", json!({"feature": "P", "command": "solid.pattern.rectangular", "params": params}));
        assert_eq!(made_of(&s), rows(&want), "{names}");
    }
}

/// A construction plane offset from a face saves where the face was when the plane was made. When
/// the plane is not built, what uses it fails instead of going back there.
#[test]
fn what_uses_an_unbuilt_plane_on_a_face_fails_instead_of_going_back_to_where_the_face_was() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "rise", "expression": "6 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 3, "width": 3, "height": 3, "corner": [4, 4, 40], "body_name": "Nub"}));
    let step = run(
        &mut s,
        "solid.box",
        json!({"length": 10, "width": 10, "height": "rise", "corner": [25, 5, 10], "operation": "join", "targets": ["Base"]}),
    );
    let step = step["feature"].clone();
    let plane = run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 10, 16]}, "offset": 2, "name": "P"}))["feature"].clone();
    run(&mut s, "solid.mirror", json!({"bodies": ["Nub"], "plane": "P"}));
    let copy_height = |s: &Session| {
        let state = s.model.state();
        state.bodies.iter().find(|b| b.name == "Nub (2)").map(|b| solidcraft_kernel::measure(&b.body).unwrap().centroid.z)
    };
    let failing = |reply: &Value| -> Vec<String> {
        reply["failing"].as_array().into_iter().flatten().filter_map(|f| f["feature"].as_str().map(String::from)).collect()
    };
    // The plane is at 10 + 16 + 2 = 28 once the step is taller; the nub's middle is at 41.5.
    run(&mut s, "parameters.change", json!({"name": "rise", "expression": "16 mm"}));
    assert!((copy_height(&s).unwrap() - 14.5).abs() < 1e-6, "{:?}", copy_height(&s));
    for (suppressed, broken) in [(&plane, &["Mirror1"][..]), (&step, &["P", "Mirror1"][..])] {
        let reply = run(&mut s, "timeline.suppress", json!({"feature": suppressed}));
        assert_eq!(failing(&reply), broken, "{reply}");
        assert_eq!(copy_height(&s), None, "no copy where the face used to be");
        run(&mut s, "edit.undo", json!({}));
        assert!((copy_height(&s).unwrap() - 14.5).abs() < 1e-6, "{:?}", copy_height(&s));
    }
}

/// A box, plane `P` 5 mm above its top, and a pin on a circle sketch `S` on `P`, with `P` moved
/// behind them, as designs saved before 0.78.0 can hold it.
fn pin_on_a_later_plane() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 10, 10]}, "offset": 5, "name": "P"}));
    run(&mut s, "sketch.create", json!({"plane": "P", "name": "S"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 3, "operation": "new", "body_name": "Pin", "name": "Raise"}));
    assert_eq!(pin_height(&s), Some([15.0, 18.0]));
    run(&mut s, "timeline.reorder", json!({"feature": "P", "position": 3, "allow_errors": true}));
    assert_eq!(names_in_order(&s), ["Box1", "S", "Raise", "P"]);
    s
}

fn names_in_order(s: &Session) -> Vec<&str> {
    s.doc.features.iter().map(|f| f.name.as_str()).collect()
}

/// The bottom and top of the body `Pin`, when it is there.
fn pin_height(s: &Session) -> Option<[f64; 2]> {
    let bounds = s.model.state().body("Pin")?.body.exact_bounds().ok()?;
    Some([bounds.min.z, bounds.max.z].map(|z| (z * 1e6).round() / 1e6))
}

fn failed_features(s: &Session) -> Vec<&str> {
    s.doc.features.iter().filter(|f| s.model.result(f.id).is_some_and(|r| r.error.is_some())).map(|f| f.name.as_str()).collect()
}

/// #45535: a plane on a face that comes after its sketch has not failed. The sketch builds where the
/// plane was saved, and so does what follows it; its plane can be asked for too, as Project does.
#[test]
fn a_sketch_on_a_plane_on_a_face_that_comes_later_still_builds() {
    let mut s = pin_on_a_later_plane();
    assert_eq!(failed_features(&s), Vec::<&str>::new());
    assert_eq!(pin_height(&s), Some([15.0, 18.0]));
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Base"}]}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(!failed_features(&s).contains(&"S"));
}

/// Redefine Sketch Plane onto the plane such a sketch is on already, while an extrude needs it where
/// it is: it is edited there, keeps the side it faces, and the reply says why it did not move.
#[test]
fn a_sketch_on_a_later_plane_on_a_face_is_redefined_where_an_extrude_needs_it() {
    let mut s = pin_on_a_later_plane();
    for (params, height) in [
        (json!({"sketch": "S", "plane": "P"}), [15.0, 18.0]),
        (json!({"sketch": "S", "plane": "P", "flip": true}), [12.0, 15.0]),
        (json!({"sketch": "S", "plane": "P"}), [12.0, 15.0]),
    ] {
        let reply = run(&mut s, "sketch.redefine", params);
        assert_eq!(names_in_order(&s), ["Box1", "S", "Raise", "P"]);
        assert_eq!(pin_height(&s), Some(height), "{reply}");
        assert!(reply["note"].as_str().is_some_and(|note| note.contains("stays") && note.contains("Raise")), "{reply}");
    }
}

/// Onto another such plane it is refused then: in place it would not follow that plane.
#[test]
fn a_sketch_on_a_later_plane_on_a_face_is_not_frozen_on_another_one() {
    let mut s = pin_on_a_later_plane();
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 10, 10]}, "offset": 8, "name": "Q"}));
    let refused = s.execute("sketch.redefine", &json!({"sketch": "S", "plane": "Q"})).unwrap_err().to_string();
    assert!(refused.contains("Q comes after S in the timeline") && refused.contains("Raise"), "{refused}");
    assert_eq!(names_in_order(&s), ["Box1", "S", "Raise", "P", "Q"]);
    assert_eq!(pin_height(&s), Some([15.0, 18.0]));
}

/// Picking the same plane again in Redefine Sketch Plane brings a saved design into order.
#[test]
fn a_sketch_on_a_later_plane_on_a_face_moves_after_it_when_the_plane_is_picked_again() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 10, 10]}, "offset": 5, "name": "P"}));
    run(&mut s, "sketch.create", json!({"plane": "P", "name": "S"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.reorder", json!({"feature": "P", "position": 2, "allow_errors": true}));
    assert_eq!(names_in_order(&s), ["Box1", "S", "P"]);
    let reply = run(&mut s, "sketch.redefine", json!({"sketch": "S", "plane": "P"}));
    assert_eq!(names_in_order(&s), ["Box1", "P", "S"]);
    assert!(reply["note"].as_str().is_some_and(|note| note.contains("S moved after P")), "{reply}");
}

/// Whether the plane is not built or not built yet is told apart also when the model before the
/// sketch is the same in both orders and the evaluation is kept.
#[test]
fn a_suppressed_plane_on_a_face_fails_its_sketch_only_when_it_comes_first() {
    let mut s = pin_on_a_later_plane();
    let to = |s: &mut Session, position: usize| run(s, "timeline.reorder", json!({"feature": "P", "position": position, "allow_errors": true}));
    run(&mut s, "timeline.suppress", json!({"feature": "P"}));
    assert_eq!(pin_height(&s), Some([15.0, 18.0]), "nothing after the sketch matters to it");
    for _ in 0..2 {
        to(&mut s, 1);
        assert_eq!(names_in_order(&s), ["Box1", "P", "S", "Raise"]);
        assert_eq!(failed_features(&s), ["S", "Raise"]);
        to(&mut s, 3);
        assert_eq!(names_in_order(&s), ["Box1", "S", "Raise", "P"]);
        assert_eq!(failed_features(&s), Vec::<&str>::new());
    }
}

/// The same for a plane built on such a plane, in a design with a component.
#[test]
fn a_plane_built_on_a_later_plane_on_a_face_still_builds_beside_a_component() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 10, 10]}, "offset": 5, "name": "P"}));
    run(&mut s, "construct.plane.offset", json!({"base": "P", "offset": 2, "name": "Q"}));
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "timeline.reorder", json!({"feature": "P", "position": 2, "allow_errors": true}));
    assert_eq!(names_in_order(&s)[1..], ["Q", "P"]);
    assert_eq!(failed_features(&s), Vec::<&str>::new());
}

/// An edit does not put a feature on a plane on a face that comes after it: Redefine Sketch Plane
/// moves the sketch after the plane, so it follows the plane, and Edit Feature says to.
#[test]
fn an_edit_onto_a_later_plane_on_a_face_does_not_freeze_the_feature_there() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Base"], "plane": "XZ", "name": "M"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 10, 10]}, "offset": 5, "name": "P"}));
    let params = json!({"bodies": ["Base"], "plane": "P"});
    let refused = s.execute("timeline.redefine", &json!({"feature": "M", "command": "solid.mirror", "params": params})).unwrap_err().to_string();
    assert!(refused.contains("P comes after M in the timeline"), "{refused}");
    let reply = run(&mut s, "sketch.redefine", json!({"sketch": "S", "plane": "P"}));
    assert_eq!(names_in_order(&s)[1..], ["M", "P", "S"], "{reply}");
}

/// What 0.79.0 refused because the plane was not built is still refused now that a feature before
/// such a plane builds: an edit, a redefine or a new feature before the history marker would stay
/// where the plane was saved without a word. Each of these was run on 0.79.0, which refused it with
/// "construction plane `P` is on a face and is not built". The refusal changes nothing.
#[test]
fn what_would_freeze_on_a_later_plane_on_a_face_is_refused_as_before() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.circle.center", json!({"center": [5, 5], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 30, "name": "Q"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Base"], "plane": "XZ", "name": "M"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 10, 10]}, "offset": 5, "name": "P"}));
    run(&mut s, "construct.plane.offset", json!({"base": "P", "offset": 2, "name": "OnP"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": -30, "name": "Plain"}));
    let id = |s: &Session, name: &str| s.doc.features.iter().find(|f| f.name == name).map(|f| f.id).unwrap();
    let on = |s: &Session, name: &str| json!({"type": "construction", "feature": id(s, name)});
    let (p, on_p, plain) = (on(&s, "P"), on(&s, "OnP"), on(&s, "Plain"));
    let refused = |s: &mut Session, command: &str, params: Value, why: &str| {
        let before = s.doc.clone();
        let error = s.execute(command, &params).unwrap_err().to_string();
        assert!(error.contains(why), "{command} {params}: {error}");
        assert_eq!(*s.doc, *before, "{command} {params}");
    };
    refused(&mut s, "timeline.edit", json!({"feature": "M", "set": {"plane": p}}), "P comes after M in the timeline");
    refused(&mut s, "timeline.edit", json!({"feature": "M", "set": {"plane": on_p}}), "P comes after M in the timeline");
    refused(&mut s, "timeline.edit", json!({"feature": "S", "set": {"plane": p}}), "P comes after S in the timeline");
    refused(&mut s, "timeline.edit", json!({"feature": "Q", "set": {"plane": {"base": p}}}), "P comes after Q in the timeline");
    let redefined = json!({"feature": "Q", "command": "construct.plane.offset", "params": {"base": "P", "offset": 3}});
    refused(&mut s, "timeline.redefine", redefined, "P comes after Q in the timeline");
    // A plane that stands on no face never failed there: it is found wherever it is.
    run(&mut s, "timeline.edit", json!({"feature": "M", "set": {"plane": plain}}));

    let before_p = s.doc.feature_index(id(&s, "P")).unwrap();
    run(&mut s, "timeline.roll_to", json!({"position": before_p}));
    refused(&mut s, "solid.mirror", json!({"bodies": ["Base"], "plane": "P"}), "P");
    refused(&mut s, "construct.plane.offset", json!({"base": "P", "offset": 3}), "P");
    refused(&mut s, "sketch.create", json!({"plane": "P"}), "P");
    refused(&mut s, "timeline.edit", json!({"feature": "M", "set": {"plane": p}}), "P comes after M in the timeline");
}

/// In a saved design that has a feature on such a plane already, the rest of that feature can be
/// edited, which 0.79.0 refused. Another such plane is refused, as it was there.
#[test]
fn a_feature_already_on_a_later_plane_on_a_face_can_be_edited_but_not_put_on_another_one() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_name": "Small"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 10, 10]}, "offset": 5, "name": "P"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Base"], "plane": "P", "name": "M"}));
    let other = run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 10, 10]}, "offset": 8, "name": "P2"}))["feature"].clone();
    run(&mut s, "timeline.reorder", json!({"feature": "P", "position": 3, "allow_errors": true}));
    assert_eq!(names_in_order(&s)[2..], ["M", "P", "P2"]);
    run(&mut s, "timeline.edit", json!({"feature": "M", "set": {"bodies": ["Small"]}}));
    assert_eq!(failed_features(&s), Vec::<&str>::new());
    let set = json!({"plane": {"type": "construction", "feature": other}});
    let refused = s.execute("timeline.edit", &json!({"feature": "M", "set": set})).unwrap_err().to_string();
    assert!(refused.contains("P2 comes after M in the timeline"), "{refused}");
    let params = json!({"bodies": ["Small"], "plane": "P2"});
    let refused = s.execute("timeline.redefine", &json!({"feature": "M", "command": "solid.mirror", "params": params})).unwrap_err().to_string();
    assert!(refused.contains("P2 comes after M in the timeline"), "{refused}");
}

/// A plane is not put on a face while a sketch before it uses it: 0.79.0 made that edit and the
/// sketch failed with the reason; built where the plane was saved, it would stop following it
/// without a word. Once the sketch comes after the plane, the edit is made and the sketch follows.
#[test]
fn a_plane_used_by_an_earlier_sketch_is_not_put_on_a_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.circle.center", json!({"center": [5, 5], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 3, "operation": "new", "body_name": "Pin", "name": "Raise"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 30, "name": "Q"}));
    run(&mut s, "sketch.redefine", json!({"sketch": "S", "plane": "Q"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 10, 10]}, "offset": 5, "name": "OnFace"}));
    assert_eq!(names_in_order(&s), ["Box1", "S", "Raise", "Q", "OnFace"]);
    let on_face = s.doc.features.iter().find(|f| f.name == "OnFace").map(|f| serde_json::to_value(&f.kind).unwrap()["plane"].clone()).unwrap();
    let redefined = json!({"feature": "Q", "command": "construct.plane.offset", "params": {"base": {"face": [30, 10, 10]}, "offset": 5}});
    for (command, params) in [("timeline.redefine", redefined.clone()), ("timeline.edit", json!({"feature": "Q", "set": {"plane": on_face}}))] {
        let before = s.doc.clone();
        let refused = s.execute(command, &params).unwrap_err().to_string();
        assert!(refused.contains("S uses Q") && refused.contains("Q, which would be on a face, comes after S in the timeline"), "{refused}");
        assert_eq!(*s.doc, *before, "{command}");
    }
    // Its other values can still be changed, and the sketch follows them.
    run(&mut s, "timeline.edit", json!({"feature": "Q", "set": {"plane": {"distance": "25"}}}));
    assert_eq!(pin_height(&s), Some([25.0, 28.0]));
    run(&mut s, "timeline.reorder", json!({"feature": "Q", "position": 1}));
    run(&mut s, "timeline.redefine", redefined);
    assert_eq!(pin_height(&s), Some([15.0, 18.0]));
    run(&mut s, "timeline.edit", json!({"feature": "Box1", "set": {"height": 20}}));
    assert_eq!(pin_height(&s), Some([25.0, 28.0]));
}

/// The warning a feature built where a later plane was saved has once the plane's face moved.
fn left_behind(s: &Session, feature: &str) -> Option<String> {
    s.model.results.iter().find(|r| r.name == feature)?.warning.clone()
}

/// Two designs saved by SolidCraft 0.79.0 after plane `Q`, which comes after sketch `S` and its
/// extrude, was put 5 mm above the top of a 40 x 20 x 10 box: both failed there. They build again.
/// In `...-face-in-place` the top is where it was: the pin of radius 2, 3 high, stands at 15 to 18 mm,
/// 5 above it, and nothing is said. In `...-face-moved` the box was then made 20 mm high: the pin is
/// inside it, 10 mm under its place, and its sketch says so, also after it is built anew and after
/// it is saved and opened. Moving the plane as the warning says puts the pin at 25 to 28 mm.
#[test]
fn a_sketch_left_where_its_later_plane_was_saved_says_so_once_the_face_has_moved() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures");
    let open = |path: &std::path::Path| {
        let mut s = Session { open_stale: Some(Box::new(|_| {})), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        s.settle_recheck(true);
        s
    };
    let volume = |s: &mut Session, name: &str| {
        let measured = run(s, "inspect.measure", json!({}));
        let body = measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap().clone();
        body["volume_mm3"].as_f64().unwrap()
    };
    let pin = std::f64::consts::PI * 4.0 * 3.0;

    let mut s = open(&fixtures.join("sketch-before-its-plane-face-in-place-0.79.0.sc"));
    assert_eq!(failed_features(&s), Vec::<&str>::new());
    assert!((volume(&mut s, "Base") - 8000.0).abs() < 1e-6 && (volume(&mut s, "Pin") - pin).abs() < 1e-6);
    assert_eq!(pin_height(&s), Some([15.0, 18.0]));
    assert!(s.model.results.iter().all(|r| r.warning.is_none()), "{:?}", left_behind(&s, "S"));
    // The box made taller now leaves the pin behind as well.
    run(&mut s, "timeline.edit", json!({"feature": "Box1", "set": {"height": 25}}));
    assert_eq!(pin_height(&s), Some([15.0, 18.0]));
    assert!(left_behind(&s, "S").is_some_and(|w| w.contains("Move `Q` before `S`")), "{:?}", left_behind(&s, "S"));
    // Back where it was, it is right again.
    run(&mut s, "timeline.edit", json!({"feature": "Box1", "set": {"height": 10}}));
    assert_eq!(left_behind(&s, "S"), None);

    let mut s = open(&fixtures.join("sketch-before-its-plane-face-moved-0.79.0.sc"));
    let says = |s: &mut Session, when: &str| {
        assert!((volume(s, "Base") - 16000.0).abs() < 1e-6 && (volume(s, "Pin") - pin).abs() < 1e-6, "{when}");
        assert_eq!(pin_height(s), Some([15.0, 18.0]), "{when}");
        assert_eq!(
            left_behind(s, "S").as_deref(),
            Some(
                "built where `Q` was saved, and its face has moved since: `Q` comes after `S`. Move `Q` before `S` in the timeline so that it follows"
            ),
            "{when}"
        );
        assert_eq!(left_behind(s, "E"), None, "{when}");
    };
    says(&mut s, "opened");
    run(&mut s, "timeline.compute_all", json!({}));
    says(&mut s, "built anew");
    let saved = std::env::temp_dir().join(format!("solidcraft-left-behind-{}.sc", std::process::id()));
    run(&mut s, "file.save_as", json!({"path": saved}));
    says(&mut open(&saved), "saved and opened");
    std::fs::remove_file(&saved).unwrap();
    run(&mut s, "timeline.reorder", json!({"feature": "Q", "before": "S"}));
    assert_eq!(pin_height(&s), Some([25.0, 28.0]));
    assert!(s.model.results.iter().all(|r| r.warning.is_none()), "{:?}", left_behind(&s, "S"));
}

/// The same two designs made with SolidCraft 0.77.0, where Redefine Sketch Plane left `S` before `Q`:
/// it built the pin at 15 to 18 mm in both and said nothing. The pin stays there, and the one
/// inside the box says so. A change elsewhere that leaves the face where it is says nothing.
#[test]
fn a_design_saved_by_0_77_0_is_warned_only_when_the_face_has_moved() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures");
    for (file, moved) in [("sketch-before-its-plane-face-in-place-0.77.0.sc", false), ("sketch-before-its-plane-face-moved-0.77.0.sc", true)] {
        let mut s = Session { open_stale: Some(Box::new(|_| {})), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": fixtures.join(file)}));
        s.settle_recheck(true);
        let check = |s: &Session, when: &str| {
            assert_eq!(failed_features(s), Vec::<&str>::new(), "{file} {when}");
            assert_eq!(pin_height(s), Some([15.0, 18.0]), "{file} {when}");
            let warned = left_behind(s, "S").is_some_and(|w| w.contains("Move `Q` before `S`"));
            assert_eq!(warned, moved, "{file} {when}: {:?}", left_behind(s, "S"));
        };
        check(&s, "opened");
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "name": "Apart"}));
        run(&mut s, "timeline.edit", json!({"feature": "Apart", "set": {"height": 30}}));
        check(&s, "another box changed");
    }
}

/// A mirror sees only the plane, so one that slides in itself when the box gets longer, as the
/// middle of its face does, leaves nothing behind; one that moves away does.
#[test]
fn a_mirror_on_a_later_plane_on_a_face_is_warned_only_when_the_plane_itself_moves() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 10, 10]}, "offset": 5, "name": "P"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Base"], "plane": "P", "name": "M"}));
    run(&mut s, "timeline.reorder", json!({"feature": "P", "position": 2, "allow_errors": true}));
    assert_eq!(names_in_order(&s), ["Box1", "M", "P"]);
    assert_eq!(left_behind(&s, "M"), None);
    run(&mut s, "timeline.edit", json!({"feature": "Box1", "set": {"length": 60}}));
    assert_eq!(left_behind(&s, "M"), None);
    run(&mut s, "timeline.edit", json!({"feature": "Box1", "set": {"height": 12}}));
    assert!(left_behind(&s, "M").is_some_and(|w| w.contains("Move `P` before `M`")), "{:?}", left_behind(&s, "M"));
}

/// A pattern up to a plane on a face that comes later: its copies are asked for outside its build,
/// as an export does, and are where the build put them.
#[test]
fn the_copies_of_a_pattern_up_to_a_later_plane_on_a_face_are_found_outside_its_build() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 2, "corner": [0, 30, 0], "body_name": "Peg", "name": "Seed"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 10, 10]}, "offset": 20, "name": "P"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Seed"], "dir1": [0, 0, 1], "count1": 3, "reference1": {"plane": "P"}, "name": "Pat"}),
    );
    let copies = |s: &Session| {
        let pattern = s.doc.features.iter().find(|f| f.name == "Pat").unwrap();
        solidcraft_doc::feature_pattern_matrices(&s.doc, &s.model.state_before(pattern.id), pattern).unwrap()
    };
    let before = copies(&s);
    assert_eq!(before.len(), 2);
    run(&mut s, "timeline.reorder", json!({"feature": "P", "position": 3, "allow_errors": true}));
    assert_eq!(names_in_order(&s), ["Box1", "Seed", "Pat", "P"]);
    assert_eq!(failed_features(&s), Vec::<&str>::new());
    let after = copies(&s);
    let apart = after.iter().flatten().flatten().zip(before.iter().flatten().flatten()).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
    assert!(after.len() == before.len() && apart < 1e-9, "{after:?} {before:?}");
}

/// Two input names swapped by a feature edit: the rule that limited the length goes on limiting
/// it, and an expression reads what it read (#44370).
#[test]
fn a_rule_and_an_expression_follow_input_names_a_feature_edit_swaps() {
    let mut s = Session::default();
    let mut run = |id: &str, p: serde_json::Value| s.execute(id, &p);
    run("solid.box", serde_json::json!({"length": 10, "width": 20, "height": 30, "operation": "new", "body_name": "A"})).unwrap();
    run("parameters.add", serde_json::json!({"name": "span", "expression": "d1 * 2"})).unwrap();
    run("config.configure", serde_json::json!({"targets": ["d1"]})).unwrap();
    let rule = serde_json::json!({"id": "r", "name": "length limit", "enforce_on_edit": true, "condition": {"type": "always"},
        "effect": {"type": "parameter_range", "parameter": "d1", "minimum": "5 mm", "maximum": "25 mm"}});
    run("config.rule", serde_json::json!({ "rule": rule })).unwrap();
    run("timeline.edit", serde_json::json!({"feature": "Box1", "set": {"param_names": ["d2", "d1", "d3"]}})).unwrap();
    // The length is `d2` now.
    let refused = run("parameters.change", serde_json::json!({"name": "d2", "expression": "100 mm"}));
    assert!(refused.is_err(), "{refused:?}");
    run("parameters.change", serde_json::json!({"name": "d1", "expression": "100 mm"})).unwrap();
    let listed = run("parameters.list", serde_json::json!({})).unwrap().to_string();
    assert!(listed.contains("d2 * 2"), "{listed}");
}

/// The swapped feature's own expression follows too, and a refused edit leaves the names (#44370).
#[test]
fn a_features_own_expression_follows_the_input_names_its_edit_swaps() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 5, "height": 30, "operation": "new", "body_name": "A"}));
    run(&mut s, "parameters.change", json!({"name": "d2", "expression": "d1 * 2"}));
    let names = |s: &Session| s.doc.find_feature("Box1").unwrap().param_names.clone();
    let before = names(&s);
    let refused = s.execute("timeline.edit", &json!({"feature": "Box1", "set": {"param_names": ["d2", "d1", "d3"], "length": "nothing + 1"}}));
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(names(&s), before);
    run(&mut s, "timeline.edit", json!({"feature": "Box1", "set": {"param_names": ["d2", "d1", "d3"]}}));
    assert_eq!(names(&s), ["d2", "d1", "d3"]);
    let bounds = s.model.state().bodies[0].mesh().bounds();
    let size = bounds.max - bounds.min;
    assert!((size.x - 10.0).abs() < 1e-6 && (size.y - 20.0).abs() < 1e-6, "{size:?}");
}

/// The two edges of the test above, sent the other way round by `timeline.edit`, which gives no
/// names: a parameter that reads one still reads that edge's height (#44370).
#[test]
fn an_edit_that_gives_no_input_names_leaves_each_reader_on_its_edge() {
    fn param(s: &mut Session, name: &str) -> f64 {
        let list = run(s, "parameters.list", json!({}));
        list["parameters"].as_array().and_then(|a| a.iter().find(|p| p["name"] == name)).and_then(|p| p["value"].as_f64()).unwrap_or(f64::NAN)
    }
    fn segment_names(s: &mut Session) -> Vec<(String, String)> {
        let f = s.doc.find_feature("Bands").unwrap();
        f.kind
            .inputs()
            .iter()
            .enumerate()
            .filter(|(_, (label, _, _))| *label == "Segment height")
            .map(|(i, (_, expression, _))| (f.param_names[i].clone(), expression.clone()))
            .collect()
    }
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","active":true}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[200,100]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch":"Base"}));
    // Both edges are split at the same fractions; the y = 0 edge's first stretch is 20 mm, the
    // y = 100 edge's first is 15 mm.
    let front = json!({"point":[100,0,2],"segments":[
        {"from":0,"to":0.5,"height":"20 mm"},{"from":0.5,"to":1,"height":"15 mm"}]});
    let back = json!({"point":[100,100,2],"segments":[
        {"from":0,"to":0.5,"height":"15 mm"},{"from":0.5,"to":1,"height":"20 mm"}]});
    run(&mut s, "sheet.flange", json!({"type":"edge","edges":[front, back],"height":"20 mm","angle":"90 deg","name":"Bands"}));
    let names = segment_names(&mut s);
    assert_eq!(names.iter().map(|(_, expression)| expression.as_str()).collect::<Vec<_>>(), ["20 mm", "15 mm", "15 mm", "20 mm"], "{names:?}");
    run(&mut s, "parameters.rename", json!({"name": names[0].0, "new_name": "Front20"}));
    run(&mut s, "parameters.rename", json!({"name": names[2].0, "new_name": "Back15"}));
    assert_eq!((param(&mut s, "Front20"), param(&mut s, "Back15")), (20.0, 15.0));
    run(&mut s, "parameters.add", json!({"name": "reader", "expression": "Front20"}));
    let definition = run(&mut s, "timeline.inspect", json!({"feature": "Bands"}))["definition"].clone();
    let mut edges = definition["edges"].as_array().cloned().unwrap_or_else(|| panic!("{definition}"));
    edges.reverse();
    run(&mut s, "timeline.edit", json!({"feature": "Bands", "set": {"edges": edges}}));
    assert_eq!(param(&mut s, "reader"), 20.0, "{:?}", segment_names(&mut s));
}
