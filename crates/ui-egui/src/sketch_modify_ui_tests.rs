//! The sketch modify tool windows. Sketch Scale's toolbar button used to reach no tool and no
//! dialog, so a press ran `sketch.scale` with no parameters and the engine refused it. Mirror
//! ran as a click flow that collected entities until a right-click, took the next click as the
//! mirror line and committed at once, with nothing on screen saying what was picked.
//! `sketch.move` had no toolbar placement, no tool and no dialog either. Its only route into
//! the UI was the sketch context menu, and that went through the same empty-parameter
//! fallback, so the item reported an engine error. The rectangular pattern's click tool sent
//! a hard-coded count of 3 and could reach neither the command's second count nor either
//! spacing.

use cad_geom::det::DetMath;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;
use solidcraft_kernel::api::Vec3;

use crate::dialogs::{Kind, apply_commands};
use crate::scenario::Harness;
use crate::selection::{AXES, CURVES, POINTS, SelInput};
use crate::sketch_modify_ui::{Mod, commands};

#[test]
fn break_and_trim_click_select_the_same_piece() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0,0], [100,0]], "ids": ["target"], "infer": false})).unwrap();
    for x in [20, 70] {
        h.app.run("sketch.line", json!({"points": [[x,-10], [x,10]], "infer": false})).unwrap();
    }
    h.app.run("sketch.point", json!({"point": "on:target:40,0"})).unwrap();
    h.app.run("sketch.point", json!({"point": [60,0], "connect": false})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    let sid = h.app.session.active_sketch.unwrap();
    let before = h.app.session.model.state().sketch(sid).unwrap().sketch.clone();

    // The second pick is within the snap radius of the constrained point, on its left.
    for (pick, lo, hi) in [(50.0, 40.0, 70.0), (39.5, 20.0, 40.0)] {
        let outer = [(0.0, lo), (hi, 100.0)];
        let all = [outer[0], (lo, hi), outer[1]];
        for (command, expected) in [("sketch.break", all.as_slice()), ("sketch.trim", outer.as_slice())] {
            h.step(&json!({"start": command})).unwrap();
            if command == "sketch.trim" {
                h.step(&json!({"move": {"sketch": [pick,0]}})).unwrap();
                let preview = crate::sketch_tools::trim_hover_piece(&h.app, sid, "target").unwrap();
                assert!((preview.first().unwrap().x - lo).abs() < 1e-6 && (preview.last().unwrap().x - hi).abs() < 1e-6, "{pick}: {preview:?}");
            }
            h.step(&json!({"click": {"sketch": [pick,0]}})).unwrap();
            let state = h.app.session.model.state();
            let sk = &state.sketch(sid).unwrap().sketch;
            let mut pieces: Vec<_> = sk
                .curves
                .iter()
                .filter_map(|c| {
                    let (a, b) = c.kind.ends()?;
                    let (a, b) = (sk.point(a)?, sk.point(b)?);
                    (a.y.abs() < 1e-6 && b.y.abs() < 1e-6).then_some((a.x.min(b.x), a.x.max(b.x)))
                })
                .collect();
            pieces.sort_by(|a, b| a.0.total_cmp(&b.0));
            assert_eq!(pieces.len(), expected.len(), "{command} at {pick}: {pieces:?}");
            for ((a, b), (lo, hi)) in pieces.iter().zip(expected) {
                assert!((a - lo).abs() < 1e-6 && (b - hi).abs() < 1e-6, "{command} at {pick}: {pieces:?}");
            }
            h.step(&json!({"key": "Escape"})).unwrap();
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(h.app.session.model.state().sketch(sid).unwrap().sketch, before);
        }
    }
}

#[test]
fn break_can_still_pick_a_shared_endpoint() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0,0], [20,0], [20,10]], "ids": ["first", "second"], "infer": false})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    let sid = h.app.session.active_sketch.unwrap();
    let shared = |h: &Harness| {
        let state = h.app.session.model.state();
        let sk = &state.sketch(sid).unwrap().sketch;
        assert_eq!(sk.curves.len(), 2);
        sk.curves[0].kind.ends().unwrap().1 == sk.curves[1].kind.ends().unwrap().0
    };
    assert!(shared(&h));
    h.step(&json!({"start": "sketch.break"})).unwrap();
    h.step(&json!({"click": {"sketch": [19.95,0]}})).unwrap();
    assert!(!shared(&h));
}

/// #38073: a click on a curve that nothing crosses says what Break needs, in the app's words.
#[test]
fn break_on_a_lone_curve_says_what_it_needs() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-20,0],[20,0]]})).unwrap();
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    h.step(&json!({"start": "sketch.break"})).unwrap();
    h.step(&json!({"click": {"sketch": [5,0]}})).unwrap();
    let (message, ..) = h.app.status.clone().unwrap();
    assert!(message.contains(&tr!("sketch.error.break_needs_a_place").to_string()), "{message}");
    assert!(!message.contains("`points`"), "{message}");
}

#[test]
fn existing_patterns_reopen_from_menu_and_badge_and_edit_without_changing_surviving_ids() {
    for circular in [false, true] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,0],[20,0]],"ids":["l1"]})).unwrap();
        let cmd = if circular { "sketch.pattern.circular" } else { "sketch.pattern.rectangular" };
        let p = if circular {
            json!({"entities":["l1"],"center":"origin","count":4})
        } else {
            json!({"entities":["l1"],"dir":[0,1],"count":4,"spacing":12})
        };
        let out = h.app.run(cmd, p).unwrap();
        let before = h.app.session.doc.to_json();
        h.app.session.selection = vec![Sel::SketchCurve { id: "l2".into(), sketch: None }];
        h.settle();
        let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
        let item = menu.iter().find(|item| item.id == "ui.editSketchPattern").expect("a copy offers Edit Sketch Pattern");
        crate::context_menu::run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
        assert_eq!(h.app.session.doc.to_json(), before, "opening the editor commits nothing");
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.extra["pattern"], out["pattern"]);
        let cmds = apply_commands(&h.app, d).unwrap();
        if !circular {
            assert_eq!(cmds[0].1["dir"], json!([0.0, 1.0]));
        }
        h.app.dialog = None;
        h.settle();
        let cid = out["constraints"][0].as_str().unwrap();
        let at = crate::sketch_tools::glyph_positions().into_iter().find(|(id, _)| id == cid).expect("pattern has a badge").1;
        assert!(crate::sketch_modify_ui::double_click_pattern(&mut h.app, at));
        let d = h.app.dialog.as_mut().unwrap();
        match &mut d.kind {
            Kind::SketchModify(Mod::PatternCirc { count, .. }) | Kind::SketchModify(Mod::PatternRect { count, .. }) => *count = "5".into(),
            _ => panic!("wrong pattern editor"),
        }
        let d = h.app.dialog.clone().unwrap();
        let cmds = apply_commands(&h.app, &d).unwrap();
        let result = h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
        assert_eq!(result["curves"][0], "l2");
        assert_eq!(result["curves"].as_array().unwrap().len(), 4);
    }
}

/// A sketch on XY holding one 20 by 10 rectangle at the origin.
fn rectangle() -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
    h.settle();
    h
}

/// The optional spatial command previews without committing, survives Cancel, and applies real 3D geometry.
#[test]
fn spatial_move_dialog_applies_all_axes_and_cancel_preserves_the_sketch() {
    let mut h = rectangle();
    let ids = curve_ids(&h);
    h.app.session.selection = ids.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    h.step(&json!({"start":"sketch.move"})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(!crate::sketch_move_ui::enabled(&d.extra), "the ordinary planar mode stays available");
    let before = h.app.session.doc.to_json();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("spatial_mode".into(), json!(true));
        d.extra.insert("spatial_translate".into(), json!(["0 mm", "0 mm", "5 mm"]));
        d.extra.insert("spatial_rotation".into(), json!(["90 deg", "0 deg", "0 deg"]));
        d.extra.insert("spatial_center".into(), json!([0.0, 0.0, 0.0]));
    }
    h.frames(3);
    assert_eq!(h.app.session.doc.to_json(), before, "previewing the manipulator does not commit geometry");
    let command = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(command[0].0, "sketch.move");
    assert_eq!(command[0].1["entities"], json!(ids));
    assert_eq!(command[0].1["spatial"]["translate"], json!([0.0, 0.0, 5.0]));
    assert_eq!(command[0].1["spatial"]["rotation"], json!([90.0, 0.0, 0.0]));
    assert!(command[0].1.get("spatial_mode").is_none(), "dialog-only state stays out of the engine contract");
    h.step(&json!({"key":"Escape"})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before, "Cancel leaves planar geometry and constraints intact");
    h.app.run(&command[0].0, command[0].1.clone()).unwrap();
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert!(sk.curves.is_empty());
    assert_eq!(sk.wires.len(), 4);
    assert!(sk.wires.iter().flat_map(|wire| &wire.fit).all(|p| p.y.abs() < 1e-7 && p.z >= 5.0 - 1e-7));
}

/// A single selected line can leave the sketch plane without needing a two-dimensional selection box.
#[test]
fn spatial_move_dialog_accepts_a_single_line_without_a_planar_box() {
    let mut h = rectangle();
    let id = curve_ids(&h)[0].clone();
    h.app.session.selection = vec![Sel::SketchCurve { id: id.clone(), sketch: None }];
    h.step(&json!({"start":"sketch.move"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("spatial_mode".into(), json!(true));
        d.extra.insert("spatial_translate".into(), json!(["0 mm", "0 mm", "3 mm"]));
    }
    h.frames(3);
    let command = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(command[0].1["entities"], json!([id]));
    h.app.run(&command[0].0, command[0].1.clone()).unwrap();
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sk.curves.len(), 3, "unselected sides stay planar");
    assert_eq!(sk.wires.len(), 1);
    assert!(sk.wires[0].fit.iter().all(|p| (p.z - 3.0).abs() < 1e-7));
}

/// Each arrow changes only its own coordinate and follows the sketch Snap setting.
#[test]
fn spatial_move_axis_arrows_lock_the_other_coordinates_and_obey_snap() {
    for snap in [false, true] {
        for (axis, direction) in [(0, Vec3::X), (1, Vec3::Y), (2, Vec3::Z)] {
            let mut h = rectangle();
            h.app.run("sketch.options", json!({"snap":snap})).unwrap();
            h.app.session.selection = curve_ids(&h).into_iter().map(|id| Sel::SketchCurve { id, sketch: None }).collect();
            h.step(&json!({"start":"sketch.move"})).unwrap();
            h.app.dialog.as_mut().unwrap().extra.insert("spatial_mode".into(), json!(true));
            h.call("ui.view", json!({"view":"iso"}));
            h.frames(4);
            let name = ["x", "y", "z"][axis];
            let from = crate::gizmo::handle_point(name, Vec3::ZERO, 0.0).unwrap();
            let rect_h = h.app.viewport.rect.map(|r| r.height()).unwrap_or(600.0);
            let viewport_px = f64::from(rect_h.max(1.0)) * f64::from(h.app.viewport.pixels_per_point());
            let ctx = crate::prefs::grid_draw_context(&h.app.preferences, &h.app.session.doc.units, viewport_px);
            let step = crate::canvas::snap_step(h.app.cam.half_height(), ctx);
            let end = from + direction * (step * 12.4);
            // Project the known displacement in the orthographic sketch view, then apply
            // it at the published arrow grip. The visible shaft starts away from the pivot.
            let [from_x, from_y] = h.at(&json!({"world":[from.x,from.y,from.z]})).unwrap();
            let [end_x, end_y] = h.at(&json!({"world":[end.x,end.y,end.z]})).unwrap();
            let [grip_x, grip_y] = h.at(&json!({"handle":format!("move_{name}")})).unwrap();
            let target = [grip_x + end_x - from_x, grip_y + end_y - from_y];
            h.step(&json!({"drag":[[grip_x,grip_y],target],"steps":12})).unwrap();
            let command = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            let translate = command[0].1["spatial"]["translate"].as_array().unwrap();
            for (i, component) in translate.iter().enumerate() {
                let value = component.as_f64().unwrap();
                if i == axis {
                    let expected = step * if snap { 12.0 } else { 12.4 };
                    assert!((value - expected).abs() < step * 0.01, "axis {axis}, snap {snap}: {value} != {expected}");
                } else {
                    assert!(value.abs() < 1e-8, "axis {axis} changed coordinate {i}: {value}");
                }
            }
        }
    }
}

/// Each ring rotates about its world axis and follows the sketch Snap setting.
#[test]
fn spatial_move_rotation_rings_turn_about_each_world_axis() {
    for (snap, turn, ring_tolerance) in [(false, 32.0, 0.01), (true, 30.0, 1e-5)] {
        for (axis, name) in [(0, "rx"), (1, "ry"), (2, "rz")] {
            let mut h = rectangle();
            h.app.run("sketch.options", json!({"snap":snap})).unwrap();
            h.app.session.selection = curve_ids(&h).into_iter().map(|id| Sel::SketchCurve { id, sketch: None }).collect();
            h.step(&json!({"start":"sketch.move"})).unwrap();
            h.app.dialog.as_mut().unwrap().extra.insert("spatial_mode".into(), json!(true));
            h.call("ui.view", json!({"view":"iso"}));
            h.frames(4);
            // The published grip starts at 60 degrees. Drag across 32 degrees to
            // distinguish a free angle from the nearest five-degree step.
            let end = crate::gizmo::handle_point(name, Vec3::ZERO, 92.0).unwrap();
            h.step(&json!({"drag":[{"handle":format!("move_{name}")},{"world":[end.x,end.y,end.z]}],"steps":15})).unwrap();
            let command = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            let angles = command[0].1["spatial"]["rotation"].as_array().unwrap();
            for (i, angle) in angles.iter().enumerate() {
                let expected = if i == axis { turn } else { 0.0 };
                let tolerance = if i == axis { ring_tolerance } else { 1e-5 };
                assert!((angle.as_f64().unwrap() - expected).abs() < tolerance, "ring {name}, snap {snap}: {angles:?}");
            }
            assert_eq!(command[0].1["spatial"]["translate"], json!([0.0, 0.0, 0.0]));
        }
    }
}

/// Placing the anchor at an exact line endpoint preserves both geometry and the selected entities.
#[test]
fn spatial_move_anchor_click_snaps_to_a_line_end_without_moving_geometry() {
    let mut h = rectangle();
    h.app.session.selection = curve_ids(&h).into_iter().map(|id| Sel::SketchCurve { id, sketch: None }).collect();
    h.step(&json!({"start":"sketch.move"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("spatial_mode".into(), json!(true));
        d.extra.insert("spatial_anchor_mode".into(), json!(true));
    }
    h.call("ui.view", json!({"view":"iso"}));
    h.frames(4);
    let before = h.app.session.doc.to_json();
    let selection = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
    h.step(&json!({"click":{"world":[0,0,0]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    let command = apply_commands(&h.app, d).unwrap();
    assert_eq!(command[0].1["spatial"]["center"], json!([0.0, 0.0, 0.0]));
    assert_eq!(command[0].1["spatial"]["translate"], json!([0.0, 0.0, 0.0]));
    assert_eq!(d.inputs[0].items, selection, "anchor placement must not deselect a line");
    assert_eq!(h.app.session.doc.to_json(), before);
}

/// Pending application freezes anchor picking and pointer-driven movement in both anchor modes.
#[test]
fn spatial_move_holds_anchor_picks_and_axis_drags_while_applying() {
    for anchor_mode in [false, true] {
        let mut h = rectangle();
        h.app.session.selection = curve_ids(&h).into_iter().map(|id| Sel::SketchCurve { id, sketch: None }).collect();
        h.step(&json!({"start":"sketch.move"})).unwrap();
        {
            let d = h.app.dialog.as_mut().unwrap();
            d.extra.insert("spatial_mode".into(), json!(true));
            d.extra.insert("spatial_anchor_mode".into(), json!(anchor_mode));
            d.extra.insert("spatial_translate".into(), json!(["2 mm", "3 mm", "4 mm"]));
            d.extra.insert("spatial_rotation".into(), json!(["15 deg", "25 deg", "35 deg"]));
        }
        h.call("ui.view", json!({"view":"iso"}));
        h.frames(4);
        let anchor_at = h.at(&json!({"world":[0,0,0]})).unwrap();
        let arrow_at = h.at(&json!({"handle":"move_x"})).unwrap();
        let arrow_end = crate::gizmo::handle_point("x", Vec3::X * 5.0, 0.0).unwrap();
        let arrow_to = h.at(&json!({"world":[arrow_end.x,arrow_end.y,arrow_end.z]})).unwrap();
        let document = h.app.session.doc.to_json();
        let parameters = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let selection = h.app.session.selection.clone();
        let inputs: Vec<_> = h.app.dialog.as_ref().unwrap().inputs.iter().map(|input| input.items.clone()).collect();
        let (pending, done) = std::sync::mpsc::channel();
        h.app.applying = Some(crate::dialogs::Applying {
            done,
            ready: None,
            started: crate::now_ms(),
            cmds: parameters.clone(),
            seen: true,
            progress: Default::default(),
            quality: Default::default(),
        });

        let projection = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        assert_eq!(
            crate::sketch_move_ui::anchor_click(&mut h.app, &projection, egui::pos2(anchor_at[0] as f32, anchor_at[1] as f32)),
            anchor_mode,
            "anchor mode consumes its click while computation holds the inputs"
        );
        for action in [json!({"click":anchor_at}), json!({"drag":[arrow_at,arrow_to],"steps":12})] {
            h.step(&action).unwrap();
            let d = h.app.dialog.as_ref().unwrap();
            assert!(h.app.applying.is_some(), "the pending computation is still in progress");
            assert_eq!(apply_commands(&h.app, d).unwrap(), parameters, "anchor mode {anchor_mode}: pending Move/Copy values must stay fixed");
            assert_eq!(d.inputs.iter().map(|input| input.items.clone()).collect::<Vec<_>>(), inputs);
            assert_eq!(h.app.session.selection, selection);
            assert_eq!(h.app.session.doc.to_json(), document);
        }
        h.app.applying = None;
        drop(pending);
    }
}

/// Enter and OK must validate the visible anchor input, not reuse its last valid centre.
#[test]
fn spatial_move_rejects_invalid_visible_anchor_fields_before_applying() {
    let mut h = rectangle();
    h.app.session.selection = curve_ids(&h).into_iter().map(|id| Sel::SketchCurve { id, sketch: None }).collect();
    h.step(&json!({"start":"sketch.move"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("spatial_mode".into(), json!(true));
        d.extra.insert("spatial_anchor_mode".into(), json!(true));
        d.extra.insert("spatial_center".into(), json!([0.0, 0.0, 0.0]));
        d.extra.insert("spatial_translate".into(), json!(["2 mm", "3 mm", "4 mm"]));
    }
    h.frames(3);
    let before = h.app.session.doc.to_json();
    for axis in 0..3 {
        for invalid in ["bad", "1/0"] {
            let mut fields = ["2 mm", "3 mm", "4 mm"];
            fields[axis] = invalid;
            h.app.dialog.as_mut().unwrap().extra.insert("spatial_anchor_fields".into(), json!(fields));
            let d = h.app.dialog.as_ref().unwrap();
            assert!(apply_commands(&h.app, d).is_err(), "anchor coordinate {axis}: {invalid}");
            assert_eq!(d.extra["spatial_anchor_fields"], json!(fields), "validation keeps the visible expression");
            assert_eq!(h.app.session.doc.to_json(), before);
        }
    }
}

/// A valid last-frame anchor edit changes the pivot without changing the staged rigid motion.
#[test]
fn spatial_move_uses_a_valid_visible_anchor_and_preserves_the_staged_transform() {
    let mut h = rectangle();
    h.app.session.selection = curve_ids(&h).into_iter().map(|id| Sel::SketchCurve { id, sketch: None }).collect();
    h.step(&json!({"start":"sketch.move"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("spatial_mode".into(), json!(true));
        d.extra.insert("spatial_center".into(), json!([0.0, 0.0, 0.0]));
        d.extra.insert("spatial_translate".into(), json!(["2 mm", "3 mm", "4 mm"]));
        d.extra.insert("spatial_rotation".into(), json!(["17 deg", "31 deg", "-42 deg"]));
    }
    let before = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("spatial_anchor_mode".into(), json!(true));
        d.extra.insert("spatial_anchor_fields".into(), json!(["12 mm", "-7 mm", "8 mm"]));
    }
    let document = h.app.session.doc.to_json();
    let after = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let vector = |params: &serde_json::Value, key: &str| {
        let v = params["spatial"][key].as_array().unwrap();
        Vec3::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap(), v[2].as_f64().unwrap())
    };
    let moved = |params: &serde_json::Value, point| {
        let center = vector(params, "center");
        let angles = vector(params, "rotation");
        let rotation = crate::gizmo::turn_of([angles.x.to_radians(), angles.y.to_radians(), angles.z.to_radians()], crate::gizmo::ANGLE_ORDER);
        center + vector(params, "translate") + crate::gizmo::apply(&rotation, point - center)
    };
    assert!((vector(&after[0].1, "center") + vector(&after[0].1, "translate")).dist(Vec3::new(12.0, -7.0, 8.0)) < 1e-7);
    for point in [Vec3::ZERO, Vec3::new(20.0, 10.0, 0.0)] {
        assert!(moved(&before[0].1, point).dist(moved(&after[0].1, point)) < 1e-7);
    }
    assert_eq!(h.app.session.doc.to_json(), document);
    assert_eq!(h.app.dialog.as_ref().unwrap().extra["spatial_center"], json!([0.0, 0.0, 0.0]));
}

/// The world-space form keeps the Copy checkbox and leaves the planar source intact.
#[test]
fn spatial_move_copy_preserves_the_original_and_sends_copy_to_the_engine() {
    let mut h = rectangle();
    let ids = curve_ids(&h);
    h.app.session.selection = ids.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    h.step(&json!({"start":"sketch.move"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        let Kind::SketchModify(Mod::Move { copy, .. }) = &mut d.kind else { panic!("Move/Copy dialog") };
        *copy = true;
        d.extra.insert("spatial_mode".into(), json!(true));
        d.extra.insert("spatial_translate".into(), json!(["0 mm", "0 mm", "5 mm"]));
    }
    h.frames(3);
    let command = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(command[0].0, "sketch.move");
    assert_eq!(command[0].1["copy"], json!(true));
    assert_eq!(command[0].1["spatial"]["translate"], json!([0.0, 0.0, 5.0]));
    h.app.run(&command[0].0, command[0].1.clone()).unwrap();
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sk.curves.len(), 4);
    assert!(ids.iter().all(|id| sk.curve_index(id).is_some()));
    assert_eq!(sk.wires.len(), 4);
    assert!(sk.wires.iter().all(|wire| !ids.contains(&wire.id)));
    assert!(sk.wires.iter().flat_map(|wire| &wire.fit).all(|point| (point.z - 5.0).abs() < 1e-7));
}

/// Copy previews leave their sources available as exact anchor targets.
#[test]
fn spatial_move_copy_anchor_can_snap_to_the_unmoved_source_line() {
    let mut h = rectangle();
    h.app.run("sketch.options", json!({"snap":true})).unwrap();
    h.app.session.selection = curve_ids(&h).into_iter().map(|id| Sel::SketchCurve { id, sketch: None }).collect();
    h.step(&json!({"start":"sketch.move"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        let Kind::SketchModify(Mod::Move { copy, .. }) = &mut d.kind else { panic!("Move/Copy dialog") };
        *copy = true;
        d.extra.insert("spatial_mode".into(), json!(true));
        d.extra.insert("spatial_anchor_mode".into(), json!(true));
        d.extra.insert("spatial_translate".into(), json!(["0 mm", "30 mm", "3 mm"]));
    }
    h.frames(3);
    let before = h.app.session.doc.to_json();
    h.step(&json!({"click":{"world":[0,0,0]}})).unwrap();
    let command = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let center = command[0].1["spatial"]["center"].as_array().unwrap();
    let translate = command[0].1["spatial"]["translate"].as_array().unwrap();
    for axis in 0..3 {
        assert!((center[axis].as_f64().unwrap() + translate[axis].as_f64().unwrap()).abs() < 1e-7);
    }
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(command[0].1["copy"], json!(true));
}

/// The 3D mode still uses the sketch's drawn-point id and the document's default units.
#[test]
fn spatial_move_accepts_a_drawn_point_and_reads_bare_distances_in_inches() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    let result = h.app.run("sketch.line3d", json!({"points":[[0,0,5],[20,0,5]]})).unwrap();
    let point = format!("{}@0", result["curves"][0].as_str().unwrap());
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    h.step(&json!({"start":"sketch.move"})).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::SketchPoint { id: point.clone() }];
    d.extra.insert("spatial_mode".into(), json!(true));
    d.extra.insert("spatial_translate".into(), json!(["1", "0 mm", "0 mm"]));
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["entities"], json!([point]));
    assert_eq!(commands[0].1["spatial"]["center"], json!([0.0, 0.0, 5.0]));
    assert_eq!(commands[0].1["spatial"]["translate"], json!([25.4, 0.0, 0.0]));
    assert!(commands[0].1.get("z").is_none());
}

#[test]
fn spatial_move_retries_a_center_pick_after_an_invalid_expression_is_fixed() {
    let mut h = rectangle();
    h.app.session.selection = curve_ids(&h).into_iter().map(|id| Sel::SketchCurve { id, sketch: None }).collect();
    h.step(&json!({"start":"sketch.move"})).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.extra.insert("spatial_mode".into(), json!(true));
    d.extra.insert("spatial_center".into(), json!([10.0, 5.0, 0.0]));
    d.extra.insert("spatial_translate".into(), json!(["invalid", "0 mm", "0 mm"]));
    d.inputs[1].items = vec![Sel::SketchPoint { id: "origin".into() }];

    crate::sketch_move_ui::refresh(&mut h.app);
    let d = h.app.dialog.as_mut().unwrap();
    assert!(d.extra.get("spatial_center_pick").is_none());
    assert_eq!(d.extra["spatial_center"], json!([10.0, 5.0, 0.0]));
    assert_eq!(d.extra["spatial_translate"][0], json!("invalid"));

    d.extra.insert("spatial_translate".into(), json!(["2 mm", "0 mm", "0 mm"]));
    crate::sketch_move_ui::refresh(&mut h.app);
    let d = h.app.dialog.as_ref().unwrap();
    let command = apply_commands(&h.app, d).unwrap();
    assert_eq!(d.extra["spatial_center_pick"], json!("origin"));
    assert_eq!(command[0].1["spatial"]["center"], json!([-2.0, 0.0, 0.0]));
    assert_eq!(command[0].1["spatial"]["translate"], json!([2.0, 0.0, 0.0]));
}

#[test]
fn spatial_move_anchor_snaps_to_a_drawn_line_with_one_staged_endpoint() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true,"snap":true})).unwrap();
    let result = h.app.run("sketch.line3d", json!({"points":[[0,0,8],[40,0,8]]})).unwrap();
    let point = format!("{}@0", result["curves"][0].as_str().unwrap());
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.camera", json!({"target":[20,20,0],"distance":180}));
    h.step(&json!({"start":"sketch.move"})).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::SketchPoint { id: point.clone() }];
    d.extra.insert("spatial_mode".into(), json!(true));
    d.extra.insert("spatial_anchor_mode".into(), json!(true));
    d.extra.insert("spatial_translate".into(), json!(["0 mm", "40 mm", "0 mm"]));
    h.frames(4);

    // The segment on screen joins the moved endpoint [0,40,8] to [40,0,8].
    // The old segment is far from its new midpoint, and neither lies on the XY grid.
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let midpoint = Vec3::new(20.0, 20.0, 8.0);
    let pixel = proj.to_screen(midpoint).unwrap();
    assert!(crate::sketch_move_ui::anchor_click(&mut h.app, &proj, pixel));
    let d = h.app.dialog.as_ref().unwrap();
    let command = apply_commands(&h.app, d).unwrap();
    assert_eq!(command[0].1["entities"], json!([point]));
    assert_eq!(command[0].1["spatial"]["center"], json!([20.0, -20.0, 8.0]));
    assert_eq!(command[0].1["spatial"]["translate"], json!([0.0, 40.0, 0.0]));
}

fn curve_ids(h: &Harness) -> Vec<String> {
    let sid = h.app.session.active_sketch.unwrap();
    let st = h.app.session.model.state();
    st.sketch(sid).unwrap().sketch.curves.iter().map(|c| c.id.clone()).collect()
}

#[test]
fn the_toolbar_button_opens_a_window_instead_of_reporting_an_engine_error() {
    let mut h = rectangle();
    let before = curve_ids(&h).len();
    h.step(&json!({"start": "sketch.scale"})).unwrap();
    let d = h.app.dialog.as_ref().expect("sketch.scale opens a tool window");
    assert!(matches!(d.kind, Kind::SketchModify(Mod::Scale { .. })), "{:?}", d.kind);
    assert_eq!(d.inputs.iter().map(|i| i.label).collect::<Vec<_>>(), vec!["Entities", "Base point"]);
    // Opening the window commits nothing, and the old dead button's error is gone.
    assert_eq!(curve_ids(&h).len(), before);
    assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", h.app.status);
}

#[test]
fn the_typed_factor_reaches_the_command_unchanged() {
    let h = rectangle();
    let ids = curve_ids(&h);
    let mut inputs = vec![SelInput::new("Entities", crate::selection::CURVES, true), SelInput::new("Base point", crate::selection::POINTS, false)];
    inputs[0].items = ids.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    let k = Mod::Scale { factor: "2.5".into() };
    let out = commands(&h.app, &k, &inputs, &serde_json::Map::new()).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0, "sketch.scale");
    assert_eq!(out[0].1["factor"], json!(2.5));
    assert_eq!(out[0].1["entities"], json!(ids));
    // No base point picked: the command's own default, the sketch origin, stands.
    assert!(out[0].1.get("base").is_none(), "{}", out[0].1);
}

#[test]
fn an_expression_in_the_factor_field_is_evaluated() {
    let mut h = rectangle();
    h.app.run("parameters.add", json!({"name": "growth", "expression": "3", "unit": ""})).unwrap();
    let ids = curve_ids(&h);
    let mut inputs = vec![SelInput::new("Entities", crate::selection::CURVES, true)];
    inputs[0].items = ids.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    let out = commands(&h.app, &Mod::Scale { factor: "growth * 2".into() }, &inputs, &serde_json::Map::new()).unwrap();
    assert_eq!(out[0].1["factor"], json!(6.0));
}

#[test]
fn a_picked_base_point_loses_the_sketch_prefix_that_picking_adds() {
    let h = rectangle();
    let sid = h.app.session.active_sketch.unwrap();
    let ids = curve_ids(&h);
    let mut inputs = vec![SelInput::new("Entities", crate::selection::CURVES, true), SelInput::new("Base point", crate::selection::POINTS, false)];
    inputs[0].items = vec![Sel::SketchCurve { id: ids[0].clone(), sketch: None }];
    let point = {
        let st = h.app.session.model.state();
        st.sketch(sid).unwrap().sketch.points.first().unwrap().id.clone()
    };
    inputs[1].items = vec![Sel::SketchPoint { id: format!("{sid}:{point}") }];
    let out = commands(&h.app, &Mod::Scale { factor: "2".into() }, &inputs, &serde_json::Map::new()).unwrap();
    assert_eq!(out[0].1["base"], json!(point));
}

#[test]
fn an_empty_selection_or_a_bad_factor_is_an_error_the_window_shows() {
    let h = rectangle();
    let ids = curve_ids(&h);
    let empty = vec![SelInput::new("Entities", crate::selection::CURVES, true)];
    assert!(commands(&h.app, &Mod::Scale { factor: "2".into() }, &empty, &serde_json::Map::new()).is_err());
    let mut filled = empty.clone();
    filled[0].items = vec![Sel::SketchCurve { id: ids[0].clone(), sketch: None }];
    for bad in ["0", "-2", "", "nonsense"] {
        let r = commands(&h.app, &Mod::Scale { factor: bad.into() }, &filled, &serde_json::Map::new());
        assert!(r.is_err(), "factor `{bad}` should not reach the command: {r:?}");
    }
}

#[test]
fn the_window_scales_the_picked_geometry_and_leaves_the_rest_alone() {
    let mut h = rectangle();
    h.app.run("sketch.circle.center", json!({"center": [60, 0], "radius": 5})).unwrap();
    h.settle();
    let sid = h.app.session.active_sketch.unwrap();
    let ids = curve_ids(&h);
    let rect: Vec<String> = ids.iter().take(4).cloned().collect();
    h.step(&json!({"start": "sketch.scale"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = rect.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
        d.kind = Kind::SketchModify(Mod::Scale { factor: "2".into() });
    }
    // A frame with the picks in place: the canvas value box takes focus on the frame after a
    // pick, and Enter only applies once it has had it.
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "Enter applies and closes the window");
    let st = h.app.session.model.state();
    let sk = &st.sketch(sid).unwrap().sketch;
    let xs: Vec<f64> = sk.points.iter().map(|p| p.pos.x).collect();
    let ys: Vec<f64> = sk.points.iter().map(|p| p.pos.y).collect();
    // The rectangle doubled about the sketch origin; the circle at x = 60 did not move.
    assert!(xs.iter().any(|x| (x - 40.0).abs() < 1e-6), "{xs:?}");
    assert!(ys.iter().any(|y| (y - 20.0).abs() < 1e-6), "{ys:?}");
    assert!(xs.iter().any(|x| (x - 60.0).abs() < 1e-6), "{xs:?}");
    assert_eq!(sk.curves.len(), 5);
}

/// A sketch on XY holding a vertical line on the Y axis and a circle to its right.
fn line_and_circle() -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, -20], [0, 20]]})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [10, 0], "radius": 3})).unwrap();
    h.settle();
    h
}

fn mirror_inputs() -> Vec<SelInput> {
    vec![SelInput::new("Entities", CURVES | POINTS, true), SelInput::new("Mirror line", AXES, false)]
}

#[test]
fn the_toolbar_button_opens_a_window_with_both_picks_visible() {
    let mut h = line_and_circle();
    let before = curve_ids(&h).len();
    h.step(&json!({"start": "sketch.mirror"})).unwrap();
    let d = h.app.dialog.as_ref().expect("sketch.mirror opens a tool window");
    assert!(matches!(d.kind, Kind::SketchModify(Mod::Mirror)), "{:?}", d.kind);
    assert_eq!(d.inputs.iter().map(|i| i.label).collect::<Vec<_>>(), vec!["Entities", "Mirror line"]);
    assert!(h.app.tool.is_none(), "the dialog replaces the old click tool");
    // Opening the window commits nothing.
    assert_eq!(curve_ids(&h).len(), before);
}

#[test]
fn mirror_uses_the_only_preselected_construction_line_among_multiple_lines() {
    for second_axis in [false, true] {
        let mut h = line_and_circle();
        let ids = curve_ids(&h);
        h.app.run("sketch.construction", json!({"curves": [ids[0]], "value": true})).unwrap();
        h.app.run("sketch.line", json!({"points": [[5, -20], [5, 20]], "construction": true, "ids": ["second_axis"]})).unwrap();
        let line = if second_axis { "second_axis" } else { &ids[0] };
        let mut picks = vec![Sel::SketchCurve { id: line.into(), sketch: None }, Sel::SketchCurve { id: ids[1].clone(), sketch: None }];
        if second_axis {
            picks.reverse();
        }
        h.app.session.selection = picks.clone();
        let before = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        h.step(&json!({"start": "sketch.mirror"})).unwrap();
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].items, picks);
        assert_eq!(d.inputs[1].items, vec![Sel::SketchCurve { id: line.into(), sketch: None }]);
        assert_eq!(h.app.session.doc.to_json(), before, "opening Mirror only previews the result");
        assert_eq!(h.app.session.undo.len(), undo);
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
        let state = h.app.session.model.state();
        let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert_eq!(sketch.curves.len(), 4, "neither the reference nor the unselected construction line is copied");
        let solidcraft_engine::sketch::CurveKind::Circle { c, r } = &sketch.curves.last().unwrap().kind else { panic!("expected mirrored circle") };
        let at = sketch.point(*c).unwrap();
        let expected_x = if second_axis { 0.0 } else { -10.0 };
        assert!((at.x - expected_x).abs() < 1e-6 && at.y.abs() < 1e-6);
        assert!((*r - 3.0).abs() < 1e-6);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before);
    }
}

/// #24829: Tab and Shift+Tab move between Mirror's two pick fields, and Enter with the curves
/// picked goes on to the empty line field instead of refusing; a second Enter mirrors.
#[test]
fn mirror_tab_and_enter_move_from_the_curves_to_the_line_field() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, -30], [0, 30]], "construction": true, "ids": ["axis"]})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [10, 0], "radius": 3})).unwrap();
    h.settle();
    h.step(&json!({"start": "sketch.mirror"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 0);
    h.step(&json!({"key": "Tab"})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1, "Tab goes on to the mirror line");
    h.step(&json!({"key": "Tab", "shift": true})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 0, "Shift+Tab goes back to the curves");
    h.step(&json!({"click": {"world": [13, 0, 0]}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 0, "the circle is picked into the curves");
    h.step(&json!({"key": "Enter"})).unwrap();
    let d = h.app.dialog.as_ref().expect("Enter with the line still empty keeps the window open");
    assert_eq!(d.active, 1, "Enter goes on to the empty mirror line");
    h.step(&json!({"click": {"world": [0, 25, 0]}})).unwrap();
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    let state = h.app.session.model.state();
    let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    assert_eq!(sketch.curves.len(), 3, "the circle is mirrored");
}

/// #11700: with circles preselected, Mirror opens on the empty Mirror line. A further circle
/// clicked then joins the Entities (the line field refuses it), so every selected circle is
/// mirrored instead of the last one being dropped without a word; the line is still picked next.
#[test]
fn mirror_takes_a_circle_clicked_while_the_mirror_line_is_active_into_the_entities() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, -30], [0, 30]], "construction": true, "ids": ["axis"]})).unwrap();
    for y in [-15, 0, 15] {
        h.app.run("sketch.circle.center", json!({"center": [10, y], "radius": 3})).unwrap();
    }
    h.settle();
    h.step(&json!({"click": {"world": [13, -15, 0]}})).unwrap();
    h.step(&json!({"click": {"world": [13, 0, 0]}, "ctrl": true})).unwrap();
    h.step(&json!({"start": "sketch.mirror"})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1, "the window waits for the mirror line");
    h.step(&json!({"click": {"world": [13, 15, 0]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    let curve = |id: &str| Sel::SketchCurve { id: id.into(), sketch: None };
    assert_eq!(d.inputs[0].items, vec![curve("c1"), curve("c2"), curve("c3")]);
    assert!(d.inputs[1].items.is_empty());
    assert_eq!(d.active, 1, "the mirror line is still the next pick");
    // Clicked again, the circle leaves the Entities, as a pick in that list does.
    h.step(&json!({"click": {"world": [13, 15, 0]}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![curve("c1"), curve("c2")]);
    h.step(&json!({"click": {"world": [13, 15, 0]}})).unwrap();
    h.step(&json!({"click": {"world": [0, 25, 0]}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].items, vec![curve("axis")]);
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    let state = h.app.session.model.state();
    let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    let mut centres: Vec<(i64, i64)> = sketch
        .curves
        .iter()
        .filter_map(|c| match c.kind {
            solidcraft_engine::sketch::CurveKind::Circle { c, .. } => sketch.point(c),
            _ => None,
        })
        .filter(|p| p.x < 0.0)
        .map(|p| (p.x.round() as i64, p.y.round() as i64))
        .collect();
    centres.sort();
    assert_eq!(centres, vec![(-10, -15), (-10, 0), (-10, 15)], "every selected circle is mirrored");
}

#[test]
fn mirror_auto_line_requires_one_preselected_straight_construction_line_and_the_preference() {
    for (count, selected, enabled) in [(0, 1, true), (1, 0, true), (2, 0, true), (1, 1, true), (2, 1, true), (2, 2, true), (1, 1, false)] {
        let mut h = line_and_circle();
        let ids = curve_ids(&h);
        // A construction circle never qualifies, and ordinary lines do not count.
        h.app.run("sketch.construction", json!({"curves": [ids[1]], "value": true})).unwrap();
        if count > 0 {
            h.app.run("sketch.construction", json!({"curves": [ids[0]], "value": true})).unwrap();
        }
        if count > 1 {
            h.app.run("sketch.line", json!({"points": [[5, -20], [5, 20]], "construction": true, "ids": ["second_axis"]})).unwrap();
        }
        h.app.session.selection = vec![Sel::SketchCurve { id: ids[1].clone(), sketch: None }];
        h.app
            .session
            .selection
            .extend([ids[0].as_str(), "second_axis"].into_iter().take(selected).map(|id| Sel::SketchCurve { id: id.into(), sketch: None }));
        h.app.preferences.sketch_mirror_auto_line = enabled;
        h.step(&json!({"start": "sketch.mirror"})).unwrap();
        let d = h.app.dialog.as_ref().unwrap();
        let expected = if count > 0 && selected == 1 && enabled { vec![Sel::SketchCurve { id: ids[0].clone(), sketch: None }] } else { vec![] };
        assert_eq!(d.inputs[1].items, expected, "count={count}, selected={selected}, enabled={enabled}");
    }
}

#[test]
fn mirror_auto_line_respects_manual_references_and_only_uses_the_active_sketch() {
    let mut h = line_and_circle();
    let ids = curve_ids(&h);
    h.app.run("sketch.construction", json!({"curves": [ids[0]], "value": true})).unwrap();
    h.app.session.selection.clear();
    h.step(&json!({"start": "sketch.mirror"})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.inputs[0].items.is_empty() && d.inputs[1].items.is_empty(), "nothing is inferred without preselection");
    assert_eq!(d.active, 0);
    h.step(&json!({"key": "Escape"})).unwrap();
    let line = Sel::SketchCurve { id: ids[0].clone(), sketch: None };
    let axis = Sel::Axis { name: "X".into(), feature: None };
    h.app.session.selection = vec![axis.clone(), line.clone()];
    h.step(&json!({"start": "sketch.mirror"})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].items, vec![axis]);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.app.session.selection = vec![line];
    h.step(&json!({"start": "sketch.mirror"})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].items.len(), 1);
    h.step(&json!({"click": {"handle": "dialog:clear:Mirror line"}})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.as_ref().unwrap().inputs[1].items.is_empty(), "a cleared reference stays empty");
    h.step(&json!({"key": "Escape"})).unwrap();
    let previous_sketch = h.app.session.active_sketch;
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XZ"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, -20], [0, 20]], "construction": true, "ids": [ids[0]]})).unwrap();
    h.app.session.selection = vec![Sel::SketchCurve { id: ids[0].clone(), sketch: previous_sketch }];
    h.step(&json!({"start": "sketch.mirror"})).unwrap();
    assert!(h.app.dialog.as_ref().unwrap().inputs[1].items.is_empty(), "another sketch's construction line is not used");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.app.session.selection = vec![Sel::SketchCurve { id: ids[0].clone(), sketch: h.app.session.active_sketch }];
    h.step(&json!({"start": "sketch.mirror"})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].items, vec![Sel::SketchCurve { id: ids[0].clone(), sketch: None }]);
}

#[test]
fn the_two_picks_become_the_command() {
    let h = line_and_circle();
    let ids = curve_ids(&h);
    let (line, circle) = (ids[0].clone(), ids[1].clone());
    let mut inputs = mirror_inputs();
    inputs[0].items = vec![Sel::SketchCurve { id: circle.clone(), sketch: None }];
    inputs[1].items = vec![Sel::SketchCurve { id: line.clone(), sketch: None }];
    let out = commands(&h.app, &Mod::Mirror, &inputs, &serde_json::Map::new()).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0, "sketch.mirror");
    assert_eq!(out[0].1, json!({"entities": [circle], "line": line}));
}

#[test]
fn a_half_filled_window_is_an_error_instead_of_a_command() {
    let h = line_and_circle();
    let ids = curve_ids(&h);
    let mut only_entities = mirror_inputs();
    only_entities[0].items = vec![Sel::SketchCurve { id: ids[1].clone(), sketch: None }];
    assert!(commands(&h.app, &Mod::Mirror, &only_entities, &serde_json::Map::new()).is_err());
    let mut only_line = mirror_inputs();
    only_line[1].items = vec![Sel::SketchCurve { id: ids[0].clone(), sketch: None }];
    assert!(commands(&h.app, &Mod::Mirror, &only_line, &serde_json::Map::new()).is_err());
    // The AXES mask also takes an origin axis, which is no curve of this sketch.
    let mut origin_axis = mirror_inputs();
    origin_axis[0].items = vec![Sel::SketchCurve { id: ids[1].clone(), sketch: None }];
    origin_axis[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    assert!(commands(&h.app, &Mod::Mirror, &origin_axis, &serde_json::Map::new()).is_err());
    // The mirror line may itself be among the entities (a chain or profile picked in one action):
    // the command leaves the line in place and mirrors the rest.
    let mut line_in_both = mirror_inputs();
    line_in_both[0].items = vec![Sel::SketchCurve { id: ids[0].clone(), sketch: None }];
    line_in_both[1].items = vec![Sel::SketchCurve { id: ids[0].clone(), sketch: None }];
    assert_eq!(commands(&h.app, &Mod::Mirror, &line_in_both, &serde_json::Map::new()).unwrap()[0].1, json!({"entities": [ids[0]], "line": ids[0]}));
}

#[test]
fn the_window_reflects_the_picked_circle_across_the_line() {
    let mut h = line_and_circle();
    let sid = h.app.session.active_sketch.unwrap();
    let ids = curve_ids(&h);
    h.step(&json!({"start": "sketch.mirror"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::SketchCurve { id: ids[1].clone(), sketch: None }];
        d.inputs[1].items = vec![Sel::SketchCurve { id: ids[0].clone(), sketch: None }];
    }
    // A frame with the picks in place: the dialog reads them when it next draws.
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "Enter applies and closes the window");
    let st = h.app.session.model.state();
    let sk = &st.sketch(sid).unwrap().sketch;
    assert_eq!(sk.curves.len(), 3, "{:?}", h.app.status);
    let made = sk.curves.last().unwrap();
    // `CurveKind` is not Copy: match the field behind its reference.
    let solidcraft_engine::sketch::CurveKind::Circle { c, r } = &made.kind else { panic!("{:?}", made.kind) };
    let at = sk.point(*c).unwrap();
    assert!((at.x + 10.0).abs() < 1e-6 && at.y.abs() < 1e-6, "{at:?}");
    assert!((*r - 3.0).abs() < 1e-6, "{r}");
}

fn move_inputs(h: &Harness) -> Vec<SelInput> {
    let mut v = vec![SelInput::new("Entities", CURVES | POINTS, true), SelInput::new("Center", POINTS, false)];
    v[0].items = curve_ids(h).iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    v
}

/// A fresh Move window's values, with one field replaced. Functional record update (`..base`)
/// is a struct feature, so an enum variant has to spell every field out.
fn moved(x: &str, y: &str, angle: &str) -> Mod {
    Mod::Move { x: x.into(), y: y.into(), angle: angle.into(), copy: false, z: "0 mm".into(), three_d: false }
}

#[test]
fn the_command_now_has_a_toolbar_placement_and_opens_a_window() {
    let spec = solidcraft_engine_app::find_command("sketch.move").expect("sketch.move is registered");
    assert_eq!((spec.tab, spec.panel), ("SKETCH", "MODIFY"));
    assert_eq!(spec.icon, "sketch_move");
    assert_eq!(crate::icon_svg::resolve(spec.icon).master, "move", "reuse the finished Move drawing");

    let mut h = rectangle();
    let before = curve_ids(&h).len();
    h.step(&json!({"start": "sketch.move"})).unwrap();
    let d = h.app.dialog.as_ref().expect("sketch.move opens a tool window");
    assert!(matches!(d.kind, Kind::SketchModify(Mod::Move { .. })), "{:?}", d.kind);
    assert_eq!(d.inputs.iter().map(|i| i.label).collect::<Vec<_>>(), vec!["Entities", "Center", "From", "To"]);
    // Opening the window commits nothing, and the context menu's engine error is gone.
    assert_eq!(curve_ids(&h).len(), before);
    assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", h.app.status);
}

#[test]
fn the_context_menu_item_fills_the_window_from_the_selection() {
    let mut h = rectangle();
    let ids = curve_ids(&h);
    h.app.run("select.set", json!({"items": [{"type": "sketch_curve", "id": ids[0]}]})).unwrap();
    h.step(&json!({"start": "sketch.move"})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::SketchCurve { id: ids[0].clone(), sketch: None }]);
}

#[test]
fn the_typed_distances_and_angle_reach_the_command() {
    let h = rectangle();
    let inputs = move_inputs(&h);
    let k = Mod::Move { x: "10 mm".into(), y: "-4 mm".into(), angle: "90 deg".into(), copy: false, z: "0 mm".into(), three_d: false };
    let out = commands(&h.app, &k, &inputs, &serde_json::Map::new()).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0, "sketch.move");
    assert_eq!(out[0].1["translate"], json!([10.0, -4.0]));
    assert!((out[0].1["angle"].as_f64().unwrap() - 90.0).abs() < 1e-9, "{}", out[0].1["angle"]);
    assert_eq!(out[0].1["copy"], json!(false));
    // No centre picked: the command's own default, the sketch origin, stands.
    assert!(out[0].1.get("center").is_none(), "{}", out[0].1);
}

#[test]
fn an_expression_and_a_bare_angle_are_evaluated() {
    let mut h = rectangle();
    h.app.run("parameters.add", json!({"name": "step", "expression": "7 mm", "unit": "mm"})).unwrap();
    let inputs = move_inputs(&h);
    let k = Mod::Move { x: "step * 2".into(), y: String::new(), angle: "45".into(), copy: false, z: "0 mm".into(), three_d: false };
    let out = commands(&h.app, &k, &inputs, &serde_json::Map::new()).unwrap();
    assert_eq!(out[0].1["translate"], json!([14.0, 0.0]));
    assert!((out[0].1["angle"].as_f64().unwrap() - 45.0).abs() < 1e-9, "{}", out[0].1["angle"]);
}

#[test]
fn an_empty_window_or_a_zero_move_is_an_error_instead_of_a_command() {
    let h = rectangle();
    let empty = vec![SelInput::new("Entities", CURVES | POINTS, true)];
    assert!(commands(&h.app, &moved("5 mm", "0 mm", "0 deg"), &empty, &serde_json::Map::new()).is_err());
    // Nothing typed: the dialog says so, and no move of zero reaches the command.
    assert!(commands(&h.app, &moved("0 mm", "0 mm", "0 deg"), &move_inputs(&h), &serde_json::Map::new()).is_err());
    assert!(commands(&h.app, &moved("nonsense", "0 mm", "0 deg"), &move_inputs(&h), &serde_json::Map::new()).is_err());
}

#[test]
fn the_window_moves_the_rectangle_and_the_copy_row_leaves_the_original_behind() {
    let mut h = rectangle();
    let sid = h.app.session.active_sketch.unwrap();
    h.step(&json!({"start": "sketch.move"})).unwrap();
    // Read the ids before the dialog is borrowed mutably: `curve_ids` borrows the harness.
    let picks: Vec<Sel> = curve_ids(&h).iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = picks;
        d.kind = Kind::SketchModify(Mod::Move {
            x: "30 mm".into(),
            y: "0 mm".into(),
            angle: "0 deg".into(),
            copy: true,
            z: "0 mm".into(),
            three_d: false,
        });
    }
    // A frame with the picks in place: the canvas value box takes focus on the frame after a
    // pick, and Enter only applies once it has had it.
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "Enter applies and closes the window");
    let st = h.app.session.model.state();
    let sk = &st.sketch(sid).unwrap().sketch;
    assert_eq!(sk.curves.len(), 8, "a copy keeps the original: {:?}", h.app.status);
    let xs: Vec<f64> = sk.points.iter().map(|p| p.pos.x).collect();
    assert!(xs.iter().any(|x| x.abs() < 1e-6), "the original stays at x = 0: {xs:?}");
    assert!(xs.iter().any(|x| (x - 50.0).abs() < 1e-6), "the copy's far corner is at x = 50: {xs:?}");
}

/// #21235: Point to Point. With a From and a To point picked, X and Y follow To minus From, and
/// OK moves the picked entities so From lands on To. Without them, the typed X and Y stand.
#[test]
fn the_move_window_moves_from_one_picked_point_to_another() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    // Clear of the sketch origin, which would hold a corner drawn on it.
    h.app.run("sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [30, 20]})).unwrap();
    let rect = curve_ids(&h);
    h.app.run("sketch.point", json!({"point": [50, 40], "id": "target"})).unwrap();
    let target = "target".to_string();
    h.settle();
    let sid = h.app.session.active_sketch.unwrap();
    let corner = {
        let st = h.app.session.model.state();
        let sk = &st.sketch(sid).unwrap().sketch;
        let p = sk.points.iter().position(|p| (p.pos - cad_values::Vec2::new(10.0, 10.0)).len2() < 1e-18).unwrap();
        sk.points[p].id.clone()
    };
    h.step(&json!({"start": "sketch.move"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = rect.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
        // A typed step first: From and To take over from it once both are picked.
        d.kind = Kind::SketchModify(moved("7 mm", "7 mm", "0 deg"));
        d.inputs[2].items = vec![Sel::SketchPoint { id: corner }];
        d.inputs[3].items = vec![Sel::SketchPoint { id: target }];
    }
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    let Kind::SketchModify(k @ Mod::Move { x, y, .. }) = &d.kind else { panic!("{:?}", d.kind) };
    assert_eq!((x.as_str(), y.as_str()), ("40 mm", "30 mm"), "X and Y show To - From");
    let out = commands(&h.app, k, &d.inputs, &serde_json::Map::new()).unwrap();
    assert_eq!(out[0].1["translate"], json!([40.0, 30.0]));
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "Enter applies and closes the window: {:?}", h.app.status);
    let st = h.app.session.model.state();
    let sk = &st.sketch(sid).unwrap().sketch;
    let at: Vec<cad_values::Vec2> = sk.points.iter().map(|p| p.pos).collect();
    assert!(at.iter().filter(|p| (**p - cad_values::Vec2::new(50.0, 40.0)).len2() < 1e-12).count() >= 2, "the corner lands on the To point: {at:?}");
    assert!(at.iter().any(|p| (*p - cad_values::Vec2::new(70.0, 50.0)).len2() < 1e-12), "the far corner moved with it: {at:?}");
}

/// #36933: several To points put a copy at each, moved from From to it, and the original stays.
/// Create Copy ticks itself, the window previews every copy, and one Undo takes them all back.
#[test]
fn the_move_window_copies_to_each_to_point() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [30, 20]})).unwrap();
    let rect = curve_ids(&h);
    for (id, at) in [("from", [10, 5]), ("a", [50, 45]), ("b", [-40, 5])] {
        h.app.run("sketch.point", json!({"point": at, "id": id})).unwrap();
    }
    h.settle();
    let sid = h.app.session.active_sketch.unwrap();
    h.step(&json!({"start": "sketch.move"})).unwrap();
    let point = |id: &str| Sel::SketchPoint { id: id.into() };
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = rect.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
        d.inputs[2].toggle(vec![point("from")]);
        d.inputs[3].toggle(vec![point("a")]);
    }
    h.frames(2);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::SketchModify(Mod::Move { copy: false, .. })), "one To point is a plain move");
    h.app.dialog.as_mut().unwrap().inputs[3].toggle(vec![point("b")]);
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    let Kind::SketchModify(k @ Mod::Move { copy: true, .. }) = &d.kind else { panic!("Create Copy is not ticked: {:?}", d.kind) };
    let sent: Vec<_> =
        commands(&h.app, k, &d.inputs, &d.extra).unwrap().into_iter().map(|(cmd, p)| (cmd, p["translate"].clone(), p["copy"].clone())).collect();
    assert_eq!(sent, [("sketch.move".into(), json!([40.0, 40.0]), json!(true)), ("sketch.move".into(), json!([-50.0, 0.0]), json!(true))]);
    // Back to one To point it is the plain move the user left, and a second one copies again.
    h.app.dialog.as_mut().unwrap().inputs[3].toggle(vec![point("b")]);
    h.frames(2);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::SketchModify(Mod::Move { copy: false, .. })), "Create Copy stayed ticked");
    h.app.dialog.as_mut().unwrap().inputs[3].toggle(vec![point("b")]);
    // From itself as a To point gets no copy, and doesn't stop the others.
    h.app.dialog.as_mut().unwrap().inputs[3].toggle(vec![point("from")]);
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    let Kind::SketchModify(k) = &d.kind else { panic!("{:?}", d.kind) };
    assert_eq!(commands(&h.app, k, &d.inputs, &d.extra).unwrap().len(), 2);
    h.step(&json!({"until": {"count": {"name": "sketch_preview_curves", "value": 8}}})).unwrap();

    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "Enter applies and closes the window: {:?}", h.app.status);
    let corners = |h: &Harness, x: f64, y: f64| {
        let st = h.app.session.model.state();
        let sk = &st.sketch(sid).unwrap().sketch;
        [[x, y], [x + 20.0, y + 10.0]].iter().all(|c| sk.points.iter().any(|p| (p.pos - cad_values::Vec2::new(c[0], c[1])).len2() < 1e-12))
    };
    assert!(corners(&h, 10.0, 10.0) && corners(&h, 50.0, 50.0) && corners(&h, -40.0, 10.0), "the original and a copy at each To point");
    assert_eq!(curve_ids(&h).len(), 12);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(curve_ids(&h).len(), 4, "one Undo takes both copies back");
}

/// #19523: the Move/Copy window showed nothing until OK, so a user could not see where the
/// picked entities would land before committing the move. The window previews the move: the
/// entities are drawn where they will be, and the design itself is untouched until OK.
#[test]
fn the_move_window_previews_where_the_entities_will_land() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    // Clear of the sketch origin: a rectangle drawn from the origin keeps a corner tied to it,
    // and the solver pulls that corner back after the move.
    let made = h.app.run("sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [30, 20]})).unwrap();
    let corners: Vec<String> = made["corners"].as_object().into_iter().flatten().filter_map(|(_, v)| v.as_str().map(str::to_string)).collect();
    assert_eq!(corners.len(), 4, "{made}");
    h.settle();
    let sid = h.app.session.active_sketch.unwrap();
    h.step(&json!({"start": "sketch.move"})).unwrap();
    // Read the ids before the dialog is borrowed mutably: `curve_ids` borrows the harness.
    let picks: Vec<Sel> = curve_ids(&h).iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = picks;
        d.kind = Kind::SketchModify(Mod::Move {
            x: "30 mm".into(),
            y: "0 mm".into(),
            angle: "0 deg".into(),
            copy: false,
            z: "0 mm".into(),
            three_d: false,
        });
    }
    // The preview runs on a worker: frames until it has drawn the moved entities.
    h.step(&json!({"until": {"count": {"name": "sketch_preview_curves", "value": 4}}})).unwrap();
    // The preview draws the rectangle where the move will leave it: 30 mm further along x.
    let preview = h.app.preview.sketches.first().expect("the move is previewed");
    let xs: Vec<f64> = preview.sketch.sketch.points.iter().map(|p| p.pos.x).collect();
    assert!(
        xs.iter().any(|x| (x - 40.0).abs() < 1e-6) && xs.iter().any(|x| (x - 60.0).abs() < 1e-6),
        "the preview shows the rectangle 30 mm along x: {xs:?}"
    );
    // The design itself is untouched until OK: the rectangle is still where it was drawn.
    let now = h.app.session.model.state().sketch(sid).unwrap().sketch.clone();
    assert_eq!(now.curves.len(), 4, "the preview adds no curve");
    let xs: Vec<f64> = now.points.iter().filter(|p| corners.contains(&p.id)).map(|p| p.pos.x).collect();
    assert_eq!(xs.len(), 4, "{xs:?}");
    assert!(xs.iter().all(|x| (*x - 10.0).abs() < 1e-6 || (*x - 30.0).abs() < 1e-6), "the rectangle has not moved: {xs:?}");
}

/// #38539: Sketch Scale showed nothing until OK, so finding the right size took an OK and an undo
/// for each try. The window draws the entities at the size the typed factor gives them, follows
/// another factor, and leaves the design as it is until OK.
#[test]
fn the_scale_window_previews_the_size_the_factor_gives() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [30, 20]})).unwrap();
    h.settle();
    let sid = h.app.session.active_sketch.unwrap();
    let points = |s: &solidcraft_engine::doc::SolvedSketch| s.sketch.points.iter().map(|p| p.pos).collect::<Vec<_>>();
    let before = points(h.app.session.model.state().sketch(sid).unwrap());
    h.step(&json!({"start": "sketch.scale"})).unwrap();
    let picks: Vec<Sel> = curve_ids(&h).iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    h.app.dialog.as_mut().unwrap().inputs[0].items = picks;
    for (factor, corner) in [("2", [60.0, 40.0]), ("0.5", [15.0, 10.0])] {
        h.app.dialog.as_mut().unwrap().kind = Kind::SketchModify(Mod::Scale { factor: factor.into() });
        let there = |h: &Harness| {
            let shown = h.app.preview.sketches.first().map(|p| points(&p.sketch)).unwrap_or_default();
            shown.iter().any(|p| (p.x - corner[0]).abs() < 1e-6 && (p.y - corner[1]).abs() < 1e-6)
        };
        // The preview runs on a worker.
        for _ in 0..200 {
            h.frames_after_preview(1);
            if there(&h) {
                break;
            }
        }
        assert!(there(&h), "the far corner at {factor} times: {:?}", h.app.preview.error);
        assert_eq!(h.app.preview.sketches[0].curves.len(), 4, "the four sides are drawn");
        assert_eq!(points(h.app.session.model.state().sketch(sid).unwrap()), before, "the design is untouched until OK");
    }
}

#[test]
fn a_plain_move_takes_the_geometry_with_it() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    // Clear of the sketch origin. A rectangle drawn from the origin keeps a corner tied to it,
    // and the solver pulls that corner back after the move, which measures the solver rather
    // than this window.
    let made = h.app.run("sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [30, 20]})).unwrap();
    let corners: Vec<String> = made["corners"].as_object().into_iter().flatten().filter_map(|(_, v)| v.as_str().map(str::to_string)).collect();
    assert_eq!(corners.len(), 4, "{made}");
    h.settle();
    let sid = h.app.session.active_sketch.unwrap();
    h.step(&json!({"start": "sketch.move"})).unwrap();
    // Read the ids before the dialog is borrowed mutably: `curve_ids` borrows the harness.
    let picks: Vec<Sel> = curve_ids(&h).iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = picks;
        d.kind = Kind::SketchModify(Mod::Move {
            x: "0 mm".into(),
            y: "5 mm".into(),
            angle: "0 deg".into(),
            copy: false,
            z: "0 mm".into(),
            three_d: false,
        });
    }
    // A frame with the picks in place: the canvas value box takes focus on the frame after a
    // pick, and Enter only applies once it has had it.
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    let st = h.app.session.model.state();
    let sk = &st.sketch(sid).unwrap().sketch;
    assert_eq!(sk.curves.len(), 4, "a plain move makes nothing new: {:?}", h.app.status);
    // The rectangle's own corners, not the sketch origin, which no move touches.
    let ys: Vec<f64> = sk.points.iter().filter(|p| corners.contains(&p.id)).map(|p| p.pos.y).collect();
    assert_eq!(ys.len(), 4, "{ys:?}");
    assert!(ys.iter().all(|y| (*y - 15.0).abs() < 1e-6 || (*y - 25.0).abs() < 1e-6), "the rectangle moved up by 5 mm: {ys:?}");
    assert!(!h.app.status_undo, "nothing tied it to what stays, so nothing is let go: {:?}", h.app.status);
}

/// #2980: a rectangle drawn from the origin moves whole, and the status line says its corner's
/// coincidence with the origin was let go; its Undo button undoes the move.
#[test]
fn a_move_that_lets_go_of_the_origin_says_so_and_offers_undo() {
    let mut h = rectangle();
    let sid = h.app.session.active_sketch.unwrap();
    h.step(&json!({"start": "sketch.move"})).unwrap();
    let picks: Vec<Sel> = curve_ids(&h).iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = picks;
        d.kind = Kind::SketchModify(Mod::Move {
            x: "15 mm".into(),
            y: "0 mm".into(),
            angle: "0 deg".into(),
            copy: false,
            z: "0 mm".into(),
            three_d: false,
        });
    }
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    let (msg, _, error) = h.app.status.clone().expect("the move says what it let go");
    assert!(!error, "{msg}");
    assert!(msg.contains("1 constraint") && msg.contains("Coincident"), "{msg}");
    assert!(h.app.status_undo, "the message offers Undo");
    let xs: Vec<f64> = h.app.session.model.state().sketch(sid).unwrap().sketch.points.iter().filter(|p| p.id != "origin").map(|p| p.pos.x).collect();
    assert!(xs.iter().all(|x| (*x - 15.0).abs() < 1e-6 || (*x - 35.0).abs() < 1e-6), "the rectangle moved whole: {xs:?}");
}

#[test]
fn escape_leaves_the_sketch_exactly_as_it_was() {
    let mut h = line_and_circle();
    let sid = h.app.session.active_sketch.unwrap();
    let undo = h.app.session.undo.len();
    let before = curve_ids(&h);
    let constraints = h.app.session.model.state().sketch(sid).unwrap().sketch.constraints.len();
    h.step(&json!({"start": "sketch.mirror"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::SketchCurve { id: before[1].clone(), sketch: None }];
        d.inputs[1].items = vec![Sel::SketchCurve { id: before[0].clone(), sketch: None }];
    }
    h.frames(2);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_eq!(curve_ids(&h), before);
    assert_eq!(h.app.session.undo.len(), undo);
    assert_eq!(h.app.session.model.state().sketch(sid).unwrap().sketch.constraints.len(), constraints);
}

#[test]
fn the_x_distance_gets_a_drag_arrow_along_the_sketch_x_axis() {
    let mut h = rectangle();
    h.step(&json!({"start": "sketch.move"})).unwrap();
    // Read the ids before the dialog is borrowed mutably: `curve_ids` borrows the harness.
    let picks: Vec<Sel> = curve_ids(&h).iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = picks;
    }
    let sid = h.app.session.active_sketch.unwrap();
    let x = h.app.session.world_state().unwrap().sketch(sid).unwrap().plane.x;
    let d = h.app.dialog.as_ref().unwrap();
    let (_, dir) = crate::canvas::anchor(&h.app, d).expect("a picked sketch curve anchors the manipulator");
    let dir = dir.expect("a sketch move's X Distance has a direction to drag along");
    assert!((dir - x).len() < 1e-9, "{dir:?} is not the sketch x axis {x:?}");
}

/// A sketch holding one circle, with the window for `cmd` open on it.
fn open(cmd: &str) -> (crate::scenario::Harness, String) {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 5})).unwrap();
    h.settle();
    let sid = h.app.session.active_sketch.unwrap();
    let id = h.app.session.model.state().sketch(sid).unwrap().sketch.curves[0].id.clone();
    h.step(&json!({"start": cmd})).unwrap();
    (h, id)
}

fn rect(h: &mut crate::scenario::Harness, count: &str, spacing: &str, count2: &str, spacing2: &str) {
    let d = h.app.dialog.as_mut().expect("the window opened");
    if let Kind::SketchModify(Mod::PatternRect { count: c1, spacing: s1, count2: c2, spacing2: s2, .. }) = &mut d.kind {
        *c1 = count.into();
        *s1 = spacing.into();
        *c2 = count2.into();
        *s2 = spacing2.into();
    } else {
        panic!("not the rectangular pattern window: {:?}", d.kind);
    }
}

/// The Offset window's Ends choice closes the offset, and starts open each time (#14925).
#[test]
fn offset_ends_choice_closes_the_offset() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    let params = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.clone();
    for (pick, shape) in [(1, "line"), (2, "arc")] {
        h.app.run("sketch.line", json!({"points": [[0, 20 * pick], [20, 20 * pick]], "ids": [shape]})).unwrap();
        h.step(&json!({"start": "sketch.offset"})).unwrap();
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id: shape.into(), sketch: None }];
        h.settle();
        assert!(params(&h).get("ends").is_none());
        let Kind::SketchModify(Mod::Offset { ends, .. }) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("the Offset window") };
        *ends = pick;
        h.settle();
        assert_eq!(params(&h)["ends"], shape);
        let before = h.app.session.model.state().sketch(sid).unwrap().sketch.curves.len();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        let after = h.app.session.model.state().sketch(sid).unwrap().sketch.curves.len();
        assert_eq!(after, before + 3, "the copy and its two ends");
    }
}

#[test]
fn offset_free_ends_is_opt_in_for_each_use() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["source"]})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    let params = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.clone();
    for cancel in [true, false] {
        h.step(&json!({"start": "sketch.offset"})).unwrap();
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id: "source".into(), sketch: None }];
        h.settle();
        assert!(params(&h).get("free_ends").is_none());
        h.step(&json!({"click": {"handle": "dialog:ui.offset_free_ends"}})).unwrap();
        assert_eq!(params(&h)["free_ends"], true);
        if cancel {
            h.step(&json!({"key": "Escape"})).unwrap();
            assert!(h.app.session.model.state().sketch(sid).unwrap().sketch.offsets.is_empty());
        } else {
            h.step(&json!({"key": "Enter"})).unwrap();
            h.settle();
            assert!(h.app.session.model.state().sketch(sid).unwrap().sketch.offsets[0].free_ends);
        }
    }
}

#[test]
fn two_sided_offset_shows_a_dimension_for_each_distance() {
    let (mut h, id) = open("sketch.offset");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::SketchCurve { id, sketch: None }];
    }
    h.frames(2);
    assert!(crate::scenario::handle_at("arrow").is_some(), "Distance has its dimension");
    assert!(crate::scenario::handle_at("arrow2").is_none(), "one side draws a single dimension");
    if let Kind::SketchModify(Mod::Offset { distance, distance2, mode, .. }) = &mut h.app.dialog.as_mut().unwrap().kind {
        *mode = 1;
        *distance = "9 mm".into();
        *distance2 = "2 mm".into();
    }
    h.frames(2);
    let first = crate::scenario::handle_at("arrow").expect("Distance stays on the sketch");
    let second = crate::scenario::handle_at("arrow2").expect("Distance 2 gets its own dimension");
    assert!(first.distance(second) > 20.0, "the two dimensions sit on opposite sides: {first:?} {second:?}");
}

#[test]
fn offset_takes_no_curve_on_a_corner_of_a_closed_shape_until_a_pick_opens_it() {
    use crate::sketch_modify_ui::candidate;
    use crate::viewport::Hit;
    // An arch: a rectangle with an arc across its top line, three curves at each top corner.
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [-10, -20], "p1": [10, 0]})).unwrap();
    let arc = h.app.run("sketch.arc.three_point", json!({"start": [10, 0], "end": [-10, 0], "through": [0, 6.2]})).unwrap()["curves"][0]
        .as_str()
        .unwrap()
        .to_owned();
    h.settle();
    let sketch = h.app.session.active_sketch.unwrap();
    let line = |h: &Harness, at: fn(cad_values::Vec2) -> bool| {
        let st = h.app.session.model.state();
        let sk = &st.sketch(sketch).unwrap().sketch;
        let found = sk
            .curves
            .iter()
            .find(|c| matches!(c.kind, solidcraft_engine::sketch::CurveKind::Line { a, b } if at(sk.points[a].pos) && at(sk.points[b].pos)));
        found.unwrap().id.clone()
    };
    let top = line(&h, |p| p.y.abs() < 1e-6);
    let left = line(&h, |p| (p.x + 10.0).abs() < 1e-6);
    let right = line(&h, |p| (p.x - 10.0).abs() < 1e-6);
    h.step(&json!({"start": "sketch.offset"})).unwrap();
    let offered = |h: &Harness, id: &str| {
        let hit = Hit::SketchCurve { sketch, id: id.to_owned(), straight: true, point: cad_values::Vec3::ZERO, ink_frame: None };
        candidate(h.app.dialog.as_ref().unwrap(), &h.app.session, &hit).is_some()
    };
    let click =
        |h: &mut Harness, id: &str| h.app.dialog.as_mut().unwrap().inputs[0].toggle(vec![Sel::SketchCurve { id: id.to_owned(), sketch: None }]);

    click(&mut h, &left);
    assert!(offered(&h, &arc), "one side closes nothing, so the arc is still offered");
    click(&mut h, &top);
    // The left and top lines close the rectangle (#14788).
    assert!(!offered(&h, &arc), "a curve on two corners of the closed rectangle neither highlights nor picks");
    assert!(offered(&h, &right), "an unpicked line of the rectangle is part of the shape");
    assert!(offered(&h, &top), "a picked line can be clicked to take it out");
    click(&mut h, &top);
    assert!(offered(&h, &arc), "taking the top line out opens the shape again");
}

/// Picks that close a shape refuse only a curve that meets that shape at a corner: the curves of
/// shapes apart from it still join the same Offset.
#[test]
fn offset_takes_two_separate_rectangles_and_a_circle_into_one_offset() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [-30, -10], "p1": [-10, 10]})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [10, -10], "p1": [30, 10]})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 25], "radius": 5})).unwrap();
    // A line off the first rectangle's top right corner.
    h.app.run("sketch.line", json!({"points": [[-10, 10], [-10, 25]], "ids": ["spur"]})).unwrap();
    h.settle();
    let own = curve_ids(&h).len();
    h.step(&json!({"start": "sketch.offset"})).unwrap();
    let picked = |h: &Harness| h.app.dialog.as_ref().unwrap().inputs[0].items.len();

    // Chain is on, so one line closes each rectangle.
    h.step(&json!({"click": {"sketch": [30, 3]}})).unwrap();
    assert_eq!(picked(&h), 1);
    h.step(&json!({"click": {"sketch": [-30, 3]}})).unwrap();
    assert_eq!(picked(&h), 2, "a second, separate rectangle joins the Offset");
    h.step(&json!({"click": {"sketch": [5, 25]}})).unwrap();
    assert_eq!(picked(&h), 3, "a circle joins the Offset");
    h.step(&json!({"click": {"sketch": [-10, 18]}})).unwrap();
    assert_eq!(picked(&h), 3, "a line on a corner of a closed rectangle does not");

    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    assert_eq!(curve_ids(&h).len(), own + 9, "both rectangles and the circle have a copy");
    let state = h.app.session.model.state();
    let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    let chains: Vec<(usize, bool)> = sketch.offsets.iter().map(|o| (o.sources.len(), o.closed)).collect();
    assert_eq!(chains, [(4, true), (4, true), (1, true)], "each shape is one closed chain");
}

/// Exercise the real viewport picker on closed curved boundaries, both before opening
/// Offset and while its Curves input is active. Slot caps must be curves, just like circles.
#[test]
fn offset_accepts_circles_and_slot_caps_before_and_after_opening() {
    for slot in [false, true] {
        for preselect in [false, true] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.preferences.navigation.look_at_anim = false;
            h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
            let (command, params, at, count) = if slot {
                ("sketch.slot.center_to_center", json!({"p0": [-40, 0], "p1": [-20, 0], "width": 10}), [-45, 0], 4)
            } else {
                ("sketch.circle.center", json!({"center": [-30, 0], "radius": 5}), [-35, 0], 1)
            };
            h.app.run(command, params).unwrap();
            h.call("ui.view", json!({"view": "top"}));
            h.call("ui.camera", json!({"target": [-40, 0, 0], "distance": 150}));
            h.settle();
            if preselect {
                h.step(&json!({"click": {"sketch": at}})).unwrap();
                assert!(matches!(h.app.session.selection.as_slice(), [Sel::SketchCurve { .. }]));
            }
            h.step(&json!({"start": "sketch.offset"})).unwrap();
            if !preselect {
                h.step(&json!({"click": {"sketch": at}})).unwrap();
            }
            if let Kind::SketchModify(Mod::Offset { distance, .. }) = &mut h.app.dialog.as_mut().unwrap().kind {
                *distance = "1 mm".into();
            }
            let d = h.app.dialog.as_ref().unwrap();
            assert_eq!(d.inputs[0].items.len(), 1, "slot={slot}, preselect={preselect}");
            assert!(apply_commands(&h.app, d).is_ok(), "a curved pick enables Offset");
            h.step(&json!({"key": "Enter"})).unwrap();
            h.settle();
            assert!(h.app.dialog.is_none(), "slot={slot}, preselect={preselect}: {:?}", h.app.status);
            let state = h.app.session.model.state();
            let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
            assert_eq!(sk.offsets.len(), 1);
            assert_eq!(sk.offsets[0].sources.len(), count, "Chain includes the whole closed boundary");
            assert!(sk.offsets[0].closed);
        }
    }
}

/// A circle closes a shape of its own with no corner, so it keeps nothing out of the Offset.
#[test]
fn offset_takes_other_curves_after_a_circle_or_with_chain_off() {
    use crate::sketch_modify_ui::candidate;
    use crate::viewport::Hit;
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 25], "radius": 5})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.line", json!({"points": [[20, 0], [30, 0]], "ids": ["apart"]})).unwrap();
    h.settle();
    let sketch = h.app.session.active_sketch.unwrap();
    let all = curve_ids(&h);
    h.step(&json!({"start": "sketch.offset"})).unwrap();
    let refused = |h: &Harness| -> Vec<String> {
        let d = h.app.dialog.as_ref().unwrap();
        let hit = |id: &String| Hit::SketchCurve { sketch, id: id.clone(), straight: true, point: cad_values::Vec3::ZERO, ink_frame: None };
        all.iter().filter(|id| candidate(d, &h.app.session, &hit(id)).is_none()).cloned().collect()
    };
    let pick = |h: &mut Harness, ids: &[String]| {
        h.app.dialog.as_mut().unwrap().inputs[0].items = ids.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    };
    pick(&mut h, &all[..1]);
    assert!(refused(&h).is_empty(), "a picked circle refuses nothing");
    if let Kind::SketchModify(Mod::Offset { chain, .. }) = &mut h.app.dialog.as_mut().unwrap().kind {
        *chain = false;
    }
    pick(&mut h, &all[1..5]);
    assert!(refused(&h).is_empty(), "with Chain off, four picked lines that close refuse no curve apart from them");
}

#[test]
fn rectangular_pattern_window_opens_instead_of_a_click_tool() {
    let (h, _) = open("sketch.pattern.rectangular");
    assert!(h.app.tool.is_none(), "the click tool still takes the command");
    let d = h.app.dialog.as_ref().expect("the window opened");
    assert!(matches!(d.kind, Kind::SketchModify(Mod::PatternRect { .. })), "{:?}", d.kind);
    assert_eq!(d.inputs.iter().map(|i| i.label).collect::<Vec<_>>(), vec!["Entities", "Direction", "Direction 2"]);
    // Nothing is committed by opening the window.
    let sid = h.app.session.active_sketch.unwrap();
    assert_eq!(h.app.session.model.state().sketch(sid).unwrap().sketch.curves.len(), 1);
}

#[test]
fn rectangular_sections_flip_and_center_independently_and_restore_even_counts_when_editing() {
    use solidcraft_engine::sketch::PatternAlignment;
    let (mut h, id) = open("sketch.pattern.rectangular");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id, sketch: None }];
    rect(&mut h, "4", "20", "2", "10");
    h.settle();
    let first = crate::scenario::handle_at("dialog:ui.spacing").unwrap();
    let second = crate::scenario::handle_at("dialog:ui.spacing_2").unwrap();
    assert!((second.x - first.x).abs() < 2.0, "the dense direction sections share the same control column: {first:?}, {second:?}");
    assert!(second.y > first.y, "the independent spacing fields belong to successive direction sections");
    for label in ["pattern.alignment", "pattern.alignment_2"] {
        let left = crate::scenario::handle_at(&format!("dialog:{label}:Flip direction")).unwrap();
        let right = crate::scenario::handle_at(&format!("dialog:{label}:Center")).unwrap();
        assert!((left.y - right.y).abs() < 2.0, "alignment choices should fit on a single line: {left:?}, {right:?}");
    }
    h.step(&json!({"click":{"handle":"dialog:pattern.alignment:Center"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:pattern.alignment_2:Flip direction"}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    let commands = apply_commands(&h.app, d).unwrap();
    assert_eq!(commands[0].1["alignment"], "center");
    assert_eq!(commands[0].1["alignment2"], "right");
    assert_eq!(commands[0].1["reversed2"], true);
    assert_eq!(commands[0].1["count"], "4");
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    let sid = h.app.session.active_sketch.unwrap();
    let pattern = h.app.session.world_state().unwrap().sketch(sid).unwrap().sketch.patterns[0].id.clone();
    assert!(crate::sketch_modify_ui::edit_pattern(&mut h.app, &pattern));
    assert!(matches!(
        h.app.dialog.as_ref().unwrap().kind,
        Kind::SketchModify(Mod::PatternRect { alignment: PatternAlignment::Center, alignment2: PatternAlignment::Right, reversed2: true, .. })
    ));
    rect(&mut h, "4", "20", "3", "10");
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_ok());
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:pattern.alignment:Flip direction"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:pattern.alignment_2:Center"}})).unwrap();
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["alignment"], "center");
    assert_eq!(commands[0].1["reversed"], true);
    assert_eq!(commands[0].1["alignment2"], "center");
    assert_eq!(commands[0].1["reversed2"], true);
}

/// #44106: in an inch design a spacing saved without a unit is in mm. The window shows it with the
/// unit, so OK leaves the copy where it was; `p + 1/8` typed there is in inches.
#[test]
fn a_pattern_spacing_saved_without_a_unit_keeps_its_length_through_the_window() {
    let copy = |h: &crate::scenario::Harness| {
        let sid = h.app.session.active_sketch.unwrap();
        let state = h.app.session.world_state().unwrap();
        let sk = &state.sketch(sid).unwrap().sketch;
        let id = format!("{}.center", sk.patterns[0].instances[0].curves[0]);
        sk.point(sk.resolve_point(&id).unwrap()).unwrap().x
    };
    let (mut h, id) = open("sketch.pattern.rectangular");
    h.app.dialog = None;
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.app.run("parameters.add", json!({"name": "p", "expression": "1"})).unwrap();
    let out = h.app.run("sketch.pattern.rectangular", json!({"entities": [id], "count": 2, "spacing": "9 mm"})).unwrap();
    let pattern = out["pattern"].as_str().unwrap().to_owned();
    let old = [("1/4", "(1/4) * 1 mm", 0.25), ("p + 1/8", "p + 1/8 mm", 25.525), ("max(p, 30)", "(max((p / 1 mm), 30)) * 1 mm", 30.0)];
    for (text, shown, x) in old {
        h.app.session.doc_mut().params.iter_mut().find(|p| p.model && p.name != "p").unwrap().expr = text.into();
        h.app.run("parameters.change", json!({"name": "p", "expression": "1 in"})).unwrap();
        assert!(crate::sketch_modify_ui::edit_pattern(&mut h.app, &pattern));
        let d = h.app.dialog.take().unwrap();
        assert!(matches!(&d.kind, Kind::SketchModify(Mod::PatternRect { spacing, .. }) if spacing == shown), "{:?}", d.kind);
        let commands = apply_commands(&h.app, &d).unwrap();
        h.app.run(&commands[0].0, commands[0].1.clone()).unwrap();
        assert!((copy(&h) - x).abs() < 1e-6, "{text}: {}", copy(&h));
    }
    assert!(crate::sketch_modify_ui::edit_pattern(&mut h.app, &pattern));
    rect(&mut h, "2", "p + 1/8", "1", "10 mm");
    let d = h.app.dialog.take().unwrap();
    let commands = apply_commands(&h.app, &d).unwrap();
    h.app.run(&commands[0].0, commands[0].1.clone()).unwrap();
    assert!((copy(&h) - 28.575).abs() < 1e-6, "typed in the window: {}", copy(&h));
}

/// #44106: every length typed in the window in an inch design is in inches, `p + 1/8` too: both
/// spacings, both extents and both lists. One in which the unit has no place is refused, unless the
/// distance type doesn't use it. The command itself reads a formula's numbers in mm, as scripts rely on.
#[test]
fn pattern_lengths_typed_in_the_window_are_in_the_designs_unit() {
    use solidcraft_engine::sketch::PatternDistance;
    let (mut h, id) = open("sketch.pattern.rectangular");
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.app.run("parameters.add", json!({"name": "p", "expression": "1"})).unwrap();
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id: id.clone(), sketch: None }];
    let start = h.app.dialog.clone().unwrap();
    // The dialog with `text` as the first direction's length, or the second's.
    let sent = |h: &Harness, how: PatternDistance, second: bool, text: &str| {
        let mut d = start.clone();
        let Kind::SketchModify(Mod::PatternRect { distance, distance2, count, count2, spacing, spacing2, extent, extent2, list, list2, .. }) =
            &mut d.kind
        else {
            panic!("the pattern window")
        };
        (*count, *count2) = if second { ("1".into(), "2".into()) } else { ("2".into(), "1".into()) };
        let (distance, spacing, extent, list) = if second { (distance2, spacing2, extent2, list2) } else { (distance, spacing, extent, list) };
        *distance = how;
        match how {
            PatternDistance::CountExtent => (*extent, *spacing) = (text.into(), "max(p, 1/4)".into()),
            PatternDistance::CountList => *list = text.into(),
            _ => *spacing = text.into(),
        }
        apply_commands(&h.app, &d)
    };
    for how in [PatternDistance::CountSpacing, PatternDistance::CountExtent, PatternDistance::CountList] {
        for second in [false, true] {
            for (text, mm) in [("0.25", 6.35), ("1/4", 6.35), ("p + 1/8", 28.575), ("p / 4", 6.35), ("3 mm", 3.0)] {
                let what = format!("{how:?} {second} {text}");
                let commands = sent(&h, how, second, text).unwrap();
                h.app.run(&commands[0].0, commands[0].1.clone()).unwrap();
                let sid = h.app.session.active_sketch.unwrap();
                let at = {
                    let state = h.app.session.world_state().unwrap();
                    let sk = &state.sketch(sid).unwrap().sketch;
                    let copy = &sk.patterns[0].instances[0].curves[0];
                    sk.point(sk.resolve_point(&format!("{copy}.center")).unwrap()).unwrap()
                };
                assert!((at.len() - mm).abs() < 1e-6, "{what}: {at:?}");
                h.app.run("edit.undo", json!({})).unwrap();
            }
            let e = sent(&h, how, second, "max(p, 1/4)").unwrap_err();
            assert!(e.contains("write the unit of each length in `max(p, 1/4)`"), "{how:?} {second}: {e}");
        }
    }
    let script = json!({"entities": [id], "count": 2, "spacing": "p + 1/8"});
    let out = h.app.run("sketch.pattern.rectangular", script).unwrap();
    let copy = out["curves"][0].as_str().unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(sid).unwrap().sketch;
    let at = sk.point(sk.resolve_point(&format!("{copy}.center")).unwrap()).unwrap();
    assert!((at.x - 25.525).abs() < 1e-6, "a script: {at:?}");
}

#[test]
fn typed_counts_and_spacings_reach_the_command_with_the_second_direction() {
    let (mut h, id) = open("sketch.pattern.rectangular");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id, sketch: None }];
    rect(&mut h, "5", "20", "2", "15 mm");
    let d = h.app.dialog.clone().unwrap();
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].0, "sketch.pattern.rectangular");
    // The click tool could only ever send a count of 3 and no second count at all.
    assert_eq!(cmds[0].1["count"], json!("5"));
    assert_eq!(cmds[0].1["spacing"], json!("20"));
    assert_eq!(cmds[0].1["count2"], json!("2"));
    assert_eq!(cmds[0].1["spacing2"], json!("15 mm"));
    assert!(cmds[0].1.get("dir").is_none(), "an unpicked direction leaves the command's own default");
}

#[test]
fn a_picked_axis_becomes_an_in_plane_direction() {
    let (mut h, id) = open("sketch.pattern.rectangular");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id, sketch: None }];
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    rect(&mut h, "3", "10", "1", "10");
    let d = h.app.dialog.clone().unwrap();
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds[0].1["dir"], json!([0.0, 1.0]), "sketch y on the XY plane");
}

#[test]
fn two_picked_lines_are_sent_as_live_references_and_restored_in_the_editor() {
    let (mut h, id) = open("sketch.pattern.rectangular");
    h.app.run("sketch.line", json!({"points":[[0,-20],[10,-20]],"ids":["dir1"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,-40],[6,-32]],"ids":["dir2"]})).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::SketchCurve { id, sketch: None }];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "dir1".into(), sketch: None }];
    d.inputs[2].items = vec![Sel::SketchCurve { id: "dir2".into(), sketch: None }];
    rect(&mut h, "3", "20", "2", "10");
    let d = h.app.dialog.clone().unwrap();
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds[0].1["direction"], "dir1");
    assert_eq!(cmds[0].1["direction2"], "dir2");
    let out = h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
    assert!(crate::sketch_modify_ui::edit_pattern(&mut h.app, out["pattern"].as_str().unwrap()));
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[1].items, vec![Sel::SketchCurve { id: "dir1".into(), sketch: None }]);
    assert_eq!(d.inputs[2].items, vec![Sel::SketchCurve { id: "dir2".into(), sketch: None }]);
    let reopened = apply_commands(&h.app, d).unwrap();
    assert_eq!(reopened[0].1["direction2"], "dir2");
}

#[test]
fn sketch_pattern_tools_are_promoted_together_and_open_from_the_toolbar() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let panels = crate::toolbar_custom::panel_lists("SKETCH");
    let (_, cmds, promoted) = panels.iter().find(|(panel, ..)| *panel == "PATTERN").unwrap();
    let ids: Vec<_> = cmds.iter().take(*promoted).map(|c| c.id).collect();
    assert_eq!(ids, ["sketch.mirror", "sketch.pattern.circular", "sketch.pattern.rectangular"]);
    for id in ids {
        h.settle();
        h.step(&json!({"click":{"handle":format!("toolbar:{id}")}})).unwrap();
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::SketchModify(_))), "{id}");
        h.step(&json!({"key":"Escape"})).unwrap();
    }
}

#[test]
fn an_axis_perpendicular_to_the_sketch_is_reported_not_silently_replaced() {
    let (mut h, id) = open("sketch.pattern.rectangular");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id, sketch: None }];
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    rect(&mut h, "3", "10", "1", "10");
    let d = h.app.dialog.clone().unwrap();
    let e = apply_commands(&h.app, &d).unwrap_err();
    assert!(e.contains("sketch plane"), "{e}");
}

/// Count expressions stay linked to parameters when sent to the command.
#[test]
fn a_count_expression_reaches_the_command_as_text() {
    let (mut h, id) = open("sketch.pattern.rectangular");
    h.app.run("parameters.add", json!({"name": "n", "expression": "4", "unit": ""})).unwrap();
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id, sketch: None }];
    rect(&mut h, "n", "10", "1", "10");
    let d = h.app.dialog.clone().unwrap();
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds[0].1["count"], json!("n"));
}

#[test]
fn bad_counts_and_an_empty_selection_are_refused_before_the_command_runs() {
    let (mut h, id) = open("sketch.pattern.rectangular");
    rect(&mut h, "5", "20", "1", "20");
    let d = h.app.dialog.clone().unwrap();
    assert!(apply_commands(&h.app, &d).unwrap_err().contains("Select"));
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id, sketch: None }];
    for bad in ["0", "2.5", "501", "wat"] {
        rect(&mut h, bad, "20", "1", "20");
        let d = h.app.dialog.clone().unwrap();
        assert!(apply_commands(&h.app, &d).is_err(), "count {bad} was accepted");
    }
    rect(&mut h, "5", "0", "1", "20");
    let d = h.app.dialog.clone().unwrap();
    assert!(apply_commands(&h.app, &d).unwrap_err().contains("Spacing"));
}

/// The spacing is a geometric value, so it gets the viewport's value box and a drag arrow
/// through the existing `canvas::anchor` machinery: along the sketch's own x by default, along
/// the picked direction once one is picked.
#[test]
fn the_spacing_gets_a_canvas_arrow_along_the_pattern_direction() {
    let (mut h, id) = open("sketch.pattern.rectangular");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id, sketch: None }];
    let d = h.app.dialog.clone().unwrap();
    let (_, dir) = crate::canvas::anchor(&h.app, &d).expect("an anchor on the picked curve");
    assert_eq!(dir, Some(cad_values::Vec3::X));
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    let d = h.app.dialog.clone().unwrap();
    let (_, dir) = crate::canvas::anchor(&h.app, &d).expect("an anchor on the picked curve");
    assert_eq!(dir, Some(cad_values::Vec3::Y));
}

/// #23878: the sketch Rectangular Pattern window has the solid pattern's Distance Type for each
/// direction. Quantity and Extent shows Extent in Spacing's place, sends it, drags it with the
/// arrow, and is the type the pattern opens with again; a new pattern by Quantity and Spacing is
/// sent as it always was.
#[test]
fn rectangular_pattern_distance_type_shows_its_fields_and_is_kept_when_editing() {
    use solidcraft_engine::sketch::{PatternDistance, SketchPatternKind};
    let (mut h, id) = open("sketch.pattern.rectangular");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id, sketch: None }];
    rect(&mut h, "5", "20", "1", "10");
    h.settle();
    let shown = |row: &str| crate::scenario::rect_of(&format!("dialog:row:{row}")).is_some();
    assert!(shown("ui.pattern_distance_type") && shown("ui.pattern_distance_type_2"), "each direction has its Distance Type");
    assert!(shown("ui.spacing") && !shown("ui.pattern_extent"), "Quantity and Spacing is the default");
    let plain = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    for key in ["distance1", "distance2", "extent1", "extent2", "copy_at_end1", "spacing_list1"] {
        assert!(plain[0].1.get(key).is_none(), "a pattern by Quantity and Spacing is sent as before: {}", plain[0].1);
    }
    let set = |h: &mut crate::scenario::Harness, f: &dyn Fn(&mut Mod)| {
        let Some(Kind::SketchModify(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("the pattern window") };
        f(k);
    };
    set(&mut h, &|k| {
        if let Mod::PatternRect { distance, extent, .. } = k {
            *distance = PatternDistance::CountExtent;
            *extent = "80 mm".into();
        }
    });
    h.settle();
    assert!(shown("ui.pattern_extent") && shown("ui.quantity") && !shown("ui.spacing"), "Extent takes Spacing's place");
    assert!(shown("ui.spacing_2") && !shown("ui.pattern_extent_2"), "the second direction keeps its own type");
    let p = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.clone();
    assert_eq!((&p["distance1"], &p["count"], &p["extent1"]), (&json!("count_extent"), &json!("5"), &json!("80 mm")), "{p}");
    assert!(p.get("spacing").is_none() && p.get("distance2").is_none(), "only what each type uses: {p}");
    // The drag arrow sets the length that is shown: the extent.
    h.step(&json!({"camera": {"yaw": 0.4, "pitch": 1.2}})).unwrap();
    // Test change: at this orbit the arrow's tip lands about 560 px right of the view's centre,
    // under the right column. Since the column docks below the axis navigator, that spot is the
    // Sketch Options card's header, which a press drags as a card; before, it was one of the card's
    // option rows, through which the press still reached the arrow. Centre the drags' span (10 mm
    // before the base to the 80 mm tip) and halve the scale, so the arrow is in the open view.
    let (at, dir) = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).expect("an anchor");
    h.app.cam.target = at + dir.expect("a direction") * 35.0;
    h.app.cam.distance *= 2.0;
    h.frames(5);
    let (at, dir) = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).expect("an anchor");
    let to = at + dir.expect("a direction") * 60.0;
    h.step(&json!({"drag": [{"handle": "arrow"}, {"world": [to.x, to.y, to.z]}], "ctrl": true})).unwrap();
    let Some(Kind::SketchModify(Mod::PatternRect { extent, spacing, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else {
        panic!("the pattern window")
    };
    let dragged = h.app.session.doc.eval(extent, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((dragged - 60.0).abs() < 0.5 && spacing == "20", "the arrow dragged to 60 mm gave an extent of {dragged} and a spacing of {spacing}");
    // Dragged back past the original, an extent stops at zero: it is a length, where a spacing
    // would turn negative and reverse the direction (#5497).
    h.frames(3);
    let (at, dir) = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).expect("an anchor");
    let to = at - dir.expect("a direction") * 10.0;
    h.step(&json!({"drag": [{"handle": "arrow"}, {"world": [to.x, to.y, to.z]}], "ctrl": true})).unwrap();
    let Some(Kind::SketchModify(k)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the pattern window") };
    assert!(!k.pattern_arrow_signed(false) && k.pattern_arrow_signed(true), "Extent stays above zero, Spacing 2 may reverse");
    let Mod::PatternRect { extent, .. } = k else { panic!("the pattern window") };
    let back = h.app.session.doc.eval(extent, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!(back >= 0.0, "the extent arrow dragged back past the original gave {back}");
    set(&mut h, &|k| {
        if let Mod::PatternRect { extent, .. } = k {
            *extent = "80 mm".into();
        }
    });
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    let sid = h.app.session.active_sketch.unwrap();
    let pattern = h.app.session.world_state().unwrap().sketch(sid).unwrap().sketch.patterns[0].clone();
    let SketchPatternKind::Rectangular { count, spacing, row, .. } = &pattern.kind else { panic!("a rectangular pattern") };
    assert_eq!((*count, *spacing, row.distance, row.extent.as_deref()), (5, 20.0, PatternDistance::CountExtent, Some("80 mm")));
    // Opened again: the same type and extent. Back to Quantity and Spacing, the edit says so.
    assert!(crate::sketch_modify_ui::edit_pattern(&mut h.app, &pattern.id));
    assert!(matches!(
        &h.app.dialog.as_ref().unwrap().kind,
        Kind::SketchModify(Mod::PatternRect { distance: PatternDistance::CountExtent, distance2: PatternDistance::CountSpacing, extent, .. }) if extent == "80 mm"
    ));
    set(&mut h, &|k| {
        if let Mod::PatternRect { distance, distance2, count2, list2, .. } = k {
            *distance = PatternDistance::CountSpacing;
            *distance2 = PatternDistance::CountList;
            *count2 = "3".into();
            *list2 = "5 mm; 10 mm;".into();
        }
    });
    h.settle();
    assert!(shown("ui.pattern_spacing_list_2") && !shown("ui.spacing_2"), "a spacing list takes Spacing 2's place");
    let p = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.clone();
    assert_eq!(
        (&p["distance1"], &p["distance2"], &p["spacing_list2"]),
        (&json!("count_spacing"), &json!("count_list"), &json!(["5 mm", "10 mm"])),
        "{p}"
    );
    assert!(p.get("extent1").is_none() && p.get("spacing2").is_none() && p["spacing"].is_string(), "{p}");
    set(&mut h, &|k| {
        assert!(k.pattern_length2().is_none(), "a spacing list has no one length for the second arrow");
        if let Mod::PatternRect { distance2, copy_at_end2, .. } = k {
            *distance2 = PatternDistance::SpacingExtent;
            *copy_at_end2 = true;
        }
    });
    let p = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.clone();
    assert_eq!((&p["distance2"], &p["copy_at_end2"], &p["copy_at_end1"]), (&json!("spacing_extent"), &json!(true), &json!(false)), "{p}");
    assert!(p.get("count2").is_none() && p["spacing2"].is_string() && p["extent2"].is_string(), "{p}");
    // In an inch design a bare gap of a spacing list is inches, as the other lengths are.
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    set(&mut h, &|k| {
        if let Mod::PatternRect { distance2, list2, .. } = k {
            *distance2 = PatternDistance::CountList;
            *list2 = "1; 2 mm".into();
        }
    });
    let p = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.clone();
    let gaps: Vec<f64> = p["spacing_list2"]
        .as_array()
        .unwrap()
        .iter()
        .map(|gap| h.app.session.doc.eval(gap.as_str().unwrap(), solidcraft_engine::doc::expr::Kind::Length).unwrap())
        .collect();
    assert!((gaps[0] - 25.4).abs() < 1e-9 && (gaps[1] - 2.0).abs() < 1e-9, "{p}");
}

/// Dragging a spacing arrow past its start flips the direction, as typing a negative spacing does
/// (#5497): the first direction's arrow and the second's both read a negative value.
#[test]
fn dragging_a_spacing_arrow_past_zero_gives_a_negative_spacing() {
    let (mut h, id) = open("sketch.pattern.rectangular");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id, sketch: None }];
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    h.app.dialog.as_mut().unwrap().inputs[2].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    rect(&mut h, "3", "20", "2", "10");
    // From above, so both arrows lie across the screen.
    h.step(&json!({"camera": {"yaw": 0.4, "pitch": 1.2}})).unwrap();
    h.frames(5);
    let spacing = |h: &crate::scenario::Harness, second: bool| {
        let Some(Kind::SketchModify(Mod::PatternRect { spacing, spacing2, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else {
            panic!("the pattern window")
        };
        h.app.session.doc.eval(if second { spacing2 } else { spacing }, solidcraft_engine::doc::expr::Kind::Length).unwrap()
    };
    let (at, dir) = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).expect("an anchor");
    let dir = dir.expect("a direction");
    let to = at - dir * 10.0;
    h.step(&json!({"drag": [{"handle": "arrow"}, {"world": [to.x, to.y, to.z]}], "ctrl": true})).unwrap();
    let v = spacing(&h, false);
    assert!((v + 10.0).abs() < 0.5, "dragging 10 mm back gave {v}");
    h.frames(3);
    let (at, _) = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).expect("an anchor");
    let dir2 = crate::sketch_modify_ui::arrow2(&h.app, h.app.dialog.as_ref().unwrap()).expect("a second direction");
    let to = at - dir2 * 6.0;
    h.step(&json!({"drag": [{"handle": "arrow2"}, {"world": [to.x, to.y, to.z]}], "ctrl": true})).unwrap();
    assert!(spacing(&h, true) < 0.0, "the second arrow stayed positive: {}", spacing(&h, true));
}

/// Dragging a one-sided offset's arrow back across its curve offsets to the other side, the same
/// as typing a negative distance (#5497). A symmetric offset uses the distance's size only, so its
/// arrow still stops short of the curve.
#[test]
fn dragging_an_offset_arrow_across_its_curve_offsets_the_other_way() {
    let made_radius = |drag: bool, symmetric: bool| {
        let (mut h, id) = open("sketch.offset");
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::SketchCurve { id, sketch: None }];
        let Kind::SketchModify(Mod::Offset { distance, mode, .. }) = &mut d.kind else { panic!("the offset window") };
        if symmetric {
            *mode = 2;
        }
        if !drag {
            *distance = "-1 mm".into();
        }
        h.step(&json!({"camera": {"yaw": 0.4, "pitch": 1.2}})).unwrap();
        h.frames(5);
        if drag {
            let (at, dir) = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).expect("an anchor");
            let to = at - dir.expect("a direction") * 1.0;
            h.step(&json!({"drag": [{"handle": "arrow"}, {"world": [to.x, to.y, to.z]}], "ctrl": true})).unwrap();
        }
        let Some(Kind::SketchModify(Mod::Offset { distance, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the offset window") };
        let value = h.app.session.doc.eval(distance, solidcraft_engine::doc::expr::Kind::Length).unwrap();
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
        let st = h.app.session.model.state();
        let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        let radii: Vec<f64> = sk
            .curves
            .iter()
            .filter_map(|c| if let solidcraft_engine::sketch::CurveKind::Circle { r, .. } = c.kind { Some(r) } else { None })
            .collect();
        (value, radii)
    };
    // The circle's offset to the left of its curve is inside it; the other way is outside.
    let (dragged, radii) = made_radius(true, false);
    assert!((dragged + 1.0).abs() < 0.05, "dragging 1 mm back across the curve gave {dragged}");
    assert_eq!(radii.len(), 2, "{radii:?}");
    assert!((radii[1] - (5.0 - dragged)).abs() < 1e-6, "{radii:?}");
    let (_, typed) = made_radius(false, false);
    assert!((typed[1] - 6.0).abs() < 1e-6 && (radii[1] - typed[1]).abs() < 0.05, "dragged {radii:?}, typed {typed:?}");
    let (symmetric, _) = made_radius(true, true);
    assert!(symmetric > 0.0, "a symmetric offset's arrow went past its curve: {symmetric}");
}

/// A sketch holding one circle 30 mm out and a lone point at the origin, with the circular
/// pattern window open on it and both inputs filled. The point is the centre the pattern turns
/// around; the command has no default for it. Returns the centre's bare point id.
fn open_circ() -> (crate::scenario::Harness, String) {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.point", json!({"point": [0, 0]})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [30, 0], "radius": 10})).unwrap();
    h.settle();
    let sid = h.app.session.active_sketch.unwrap();
    let (curve, centre) = {
        let st = h.app.session.model.state();
        let sk = &st.sketch(sid).unwrap().sketch;
        let curve = sk.curves[0].id.clone();
        let centre = sk.points.iter().find(|p| p.pos.len() < 1e-9).unwrap().id.clone();
        (curve, centre)
    };
    h.step(&json!({"start": "sketch.pattern.circular"})).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::SketchCurve { id: curve, sketch: None }];
    d.inputs[1].items = vec![Sel::SketchPoint { id: format!("{sid}:{centre}") }];
    (h, centre)
}

fn circ(h: &mut crate::scenario::Harness, count: &str, angle: &str) {
    let d = h.app.dialog.as_mut().expect("the window opened");
    if let Kind::SketchModify(Mod::PatternCirc { count: c, angle: a, .. }) = &mut d.kind {
        *c = count.into();
        *a = angle.into();
    } else {
        panic!("not the circular pattern window: {:?}", d.kind);
    }
}

#[test]
fn an_empty_pen_or_finger_tap_places_a_circular_pattern_centre() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    use egui::{Event, PointerButton, Pos2};
    for source in [Source::Pen, Source::Touch] {
        let (mut h, _) = open_circ();
        let sid = h.app.session.active_sketch.unwrap();
        {
            let d = h.app.dialog.as_mut().unwrap();
            d.inputs[1].items.clear();
            d.active = 1;
        }
        h.app.cam.set_view(solidcraft_viewport::StandardView::Top);
        h.app.cam.distance = 120.0;
        h.app.cam_anim = None;
        h.frames(3);
        let p = h.call("ui.at", json!({"sketch": [10.0, 25.0]}))["result"].clone();
        let at = Pos2::new(p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32);
        let tap = |h: &mut Harness, at| {
            for phase in [Phase::Down, Phase::Up] {
                let pressed = phase == Phase::Down;
                let mut event = PointerEvent::new(source, 9, phase, at, if pressed { 0.0 } else { 0.1 });
                event.button = Some(0);
                event.buttons = u16::from(pressed);
                let events = vec![
                    Event::PointerMoved(at),
                    Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() },
                ];
                h.frame_with_input(events, PointerFrame { events: vec![event], ..Default::default() });
            }
        };
        tap(&mut h, at);
        let d = h.app.dialog.as_ref().expect("placing a centre leaves the pattern window open");
        assert!(
            matches!(d.inputs[1].items.as_slice(), [Sel::Vertex { point, .. }] if point.dist(solidcraft_engine::kernel::api::Vec3::new(10.0, 25.0, 0.0)) < 1e-4),
            "an empty tap places the circular pattern centre"
        );
        assert!(!d.confirm);
        h.app.dialog.as_mut().unwrap().active = 0;
        h.frames(30);
        let p = h.call("ui.at", json!({"sketch": [10.0, 35.0]}))["result"].clone();
        tap(&mut h, Pos2::new(p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32));
        h.settle();
        assert!(h.app.dialog.is_none(), "an empty tap still finishes the completed pattern");
        assert_eq!(h.app.session.model.state().sketch(sid).unwrap().sketch.patterns.len(), 1);
    }
}

#[test]
fn circular_pattern_window_opens_instead_of_a_click_tool() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.settle();
    h.step(&json!({"start": "sketch.pattern.circular"})).unwrap();
    assert!(h.app.tool.is_none(), "the click tool still takes the command");
    let d = h.app.dialog.as_ref().expect("the window opened");
    assert!(matches!(d.kind, Kind::SketchModify(Mod::PatternCirc { .. })), "{:?}", d.kind);
    assert_eq!(d.inputs.iter().map(|i| i.label).collect::<Vec<_>>(), vec!["Entities", "Center"]);
}

#[test]
fn the_typed_count_and_total_angle_reach_the_command() {
    let (mut h, centre) = open_circ();
    circ(&mut h, "4", "180");
    let d = h.app.dialog.clone().unwrap();
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].0, "sketch.pattern.circular");
    // The click flow could only ever send a count of 6, and never any angle.
    assert_eq!(cmds[0].1["count"], json!("4"));
    assert_eq!(cmds[0].1["angle"], json!("180"));
    assert_eq!(cmds[0].1["center"], json!(centre), "the bare point id the command resolves");
    circ(&mut h, "4", "90 deg");
    let d = h.app.dialog.clone().unwrap();
    assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1["angle"], json!("90 deg"));
}

#[test]
fn the_total_angle_has_step_arrows() {
    let (mut h, _) = open_circ();
    circ(&mut h, "4", "90 deg");
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:Total angle up"}})).unwrap();
    let d = h.app.dialog.clone().unwrap();
    assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1["angle"], json!("100 deg"));
    // No arrow writes an angle the sketch command refuses.
    for (angle, arrow) in [("10 deg", "down"), ("-360 deg", "down"), ("360 deg", "up")] {
        circ(&mut h, "4", angle);
        h.frames(3);
        h.step(&json!({"click":{"handle":format!("dialog:Total angle {arrow}")}})).ok();
        let d = h.app.dialog.clone().unwrap();
        assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1["angle"], json!(angle));
    }
    // The solid pattern's field steps the same way.
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.dialog = None;
    h.step(&json!({"start": "solid.pattern.circular"})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:Total angle down"}})).unwrap();
    let d = format!("{:?}", h.app.dialog.as_ref().unwrap().kind);
    assert!(d.contains("350 deg"), "{d}");
}

#[test]
fn circular_flip_and_center_buttons_apply_and_reopen_the_saved_placement() {
    use solidcraft_engine::sketch::{PatternAlignment, SketchPatternKind};
    let (mut h, _) = open_circ();
    circ(&mut h, "6", "90 deg");
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:Alignment:Center"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Alignment:Flip direction"}})).unwrap();
    let d = h.app.dialog.clone().unwrap();
    let params = &apply_commands(&h.app, &d).unwrap()[0].1;
    assert_eq!(params["count"], json!("6"));
    assert_eq!(params["angle"], json!("90 deg"));
    assert_eq!(params["alignment"], json!("center"));
    assert_eq!(params["reversed"], json!(true));
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    let id = {
        let state = h.app.session.world_state().unwrap();
        let pattern = &state.sketch(sid).unwrap().sketch.patterns[0];
        assert!(matches!(pattern.kind, SketchPatternKind::Circular { alignment: PatternAlignment::Center, reversed: true, .. }));
        pattern.id.clone()
    };
    assert!(crate::sketch_modify_ui::edit_pattern(&mut h.app, &id));
    assert!(matches!(
        h.app.dialog.as_ref().unwrap().kind,
        Kind::SketchModify(Mod::PatternCirc { alignment: PatternAlignment::Center, reversed: true, .. })
    ));
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:Alignment:Center"}})).unwrap();
    let d = h.app.dialog.clone().unwrap();
    let params = &apply_commands(&h.app, &d).unwrap()[0].1;
    assert_eq!(params["alignment"], json!("right"));
    assert_eq!(params["reversed"], json!(true));
}

/// Angle expressions stay linked to parameters when sent to the command.
#[test]
fn an_angle_expression_reaches_the_command_as_text() {
    let (mut h, _) = open_circ();
    h.app.run("parameters.add", json!({"name": "sweep", "expression": "120", "unit": "deg"})).unwrap();
    circ(&mut h, "3", "sweep");
    let d = h.app.dialog.clone().unwrap();
    assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1["angle"], "sweep");
}

#[test]
fn a_missing_centre_a_short_count_and_a_bad_angle_are_all_refused() {
    let (mut h, _) = open_circ();
    for bad in ["0", "400 deg", "wat"] {
        circ(&mut h, "4", bad);
        let d = h.app.dialog.clone().unwrap();
        assert!(apply_commands(&h.app, &d).unwrap_err().contains("Total angle"), "angle {bad} was accepted");
    }
    circ(&mut h, "1", "360 deg");
    let d = h.app.dialog.clone().unwrap();
    assert!(apply_commands(&h.app, &d).unwrap_err().contains("Quantity"));
    circ(&mut h, "4", "360 deg");
    h.app.dialog.as_mut().unwrap().inputs[1].items.clear();
    let d = h.app.dialog.clone().unwrap();
    assert!(apply_commands(&h.app, &d).unwrap_err().contains("centre"));
}

#[test]
fn circular_quantity_keeps_its_expression_when_reopened_and_follows_parameter_changes() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"HoleAmount","expression":"5","unit":""})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[20,0],"radius":2,"id":"seed"})).unwrap();
    h.app.start("sketch.pattern.circular");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::SketchCurve { id: "seed".into(), sketch: None }];
    d.inputs[1].items = vec![Sel::SketchPoint { id: "origin".into() }];
    if let Kind::SketchModify(Mod::PatternCirc { count, .. }) = &mut d.kind {
        *count = "HoleAmount".into();
    } else {
        panic!("expected circular pattern");
    }
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["count"], "HoleAmount");
    let out = h.app.run(&commands[0].0, commands[0].1.clone()).unwrap();
    h.app.dialog = None;
    h.app.run("parameters.change", json!({"name":"HoleAmount","expression":"7"})).unwrap();
    assert!(crate::sketch_modify_ui::edit_pattern(&mut h.app, out["pattern"].as_str().unwrap()));
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::SketchModify(Mod::PatternCirc { count, .. }) if count=="HoleAmount"));
    let sid = h.app.session.active_sketch.unwrap();
    assert_eq!(crate::open_meshing::session_world(&h.app.session).sketch(sid).unwrap().sketch.curves.len(), 7);
}

#[test]
fn mirror_origin_axis_picks_use_the_same_reference_as_symmetry() {
    for (plane, name, expected) in [("XY", "X", "x"), ("XY", "Y", "y"), ("XZ", "Z", "y"), ("YZ", "Y", "x")] {
        let mut h = Harness::new();
        h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
        h.app.run("sketch.create", json!({"plane":plane})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,3],[15,8]],"ids":["source"]})).unwrap();
        h.step(&json!({"start":"sketch.mirror"})).unwrap();
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::SketchCurve { id: "source".into(), sketch: None }];
        h.settle();
        h.step(&json!({"click":{"handle":"dialog:Mirror line"}})).unwrap();
        let on_axis = match name {
            "X" => [10, 0, 0],
            "Y" => [0, 10, 0],
            _ => [0, 0, 10],
        };
        h.step(&json!({"click":{"world":on_axis}})).unwrap();
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].items, vec![Sel::Axis { name: name.into(), feature: None }]);
        if plane == "XY" && name == "Y" {
            h.step(&json!({"shot":"mirror-origin-y-before"})).unwrap();
        }
        let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(cmds[0].1["line"], expected);
        h.frames(2);
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
        if plane == "XY" && name == "Y" {
            h.step(&json!({"shot":"mirror-origin-y-after"})).unwrap();
        }
        let st = h.app.session.model.state();
        let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert!(sk.sketch_axis_curve(expected).is_some());
        assert_eq!(sk.constraints.iter().filter(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Symmetric { .. })).count(), 2);
    }
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":{"origin":[0,5,0],"x_dir":[1,1,0],"y_dir":[-1,1,0]}})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10,3],[15,8]],"ids":["source"]})).unwrap();
    let mut inputs = mirror_inputs();
    inputs[0].items = vec![Sel::SketchCurve { id: "source".into(), sketch: None }];
    inputs[1].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    let cmds = commands(&h.app, &Mod::Mirror, &inputs, &serde_json::Map::new()).unwrap();
    assert_eq!(cmds[0].1["line"], json!({"axis":"Y"}));
    h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
}

/// #8201: on a sketch whose plane does not hold the picked origin axis, Mirror sends the axis
/// and the engine mirrors about its projection into the sketch plane.
#[test]
fn mirror_sends_an_origin_axis_outside_the_sketch_plane_for_its_projection() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":{"origin":[0,0,0],"x_dir":[0,1,-1],"y_dir":[-2,1,1]}})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10,3],[15,8]],"ids":["source"]})).unwrap();
    let mut inputs = mirror_inputs();
    inputs[0].items = vec![Sel::SketchCurve { id: "source".into(), sketch: None }];
    inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    let cmds = commands(&h.app, &Mod::Mirror, &inputs, &serde_json::Map::new()).unwrap();
    assert_eq!(cmds[0].1, json!({"entities":["source"], "line":{"axis":"X"}}));
    let out = h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
    assert_eq!(out["curves"].as_array().map(Vec::len), Some(1));
    let state = h.app.session.model.state();
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    let copy = out["curves"][0].as_str().unwrap();
    let start = sk.point(sk.resolve_point(&format!("{copy}.start")).unwrap()).unwrap();
    let end = sk.point(sk.resolve_point(&format!("{copy}.end")).unwrap()).unwrap();
    let (start, end) = ((start.x, start.y), (end.x, end.y));
    let mirrored = |p: (f64, f64), x: f64, y: f64| (p.0 - x).abs() < 1e-6 && (p.1 - y).abs() < 1e-6;
    assert!(
        (mirrored(start, -10.0, 3.0) && mirrored(end, -15.0, 8.0)) || (mirrored(start, -15.0, 8.0) && mirrored(end, -10.0, 3.0)),
        "{start:?} {end:?}"
    );
}

/// #18448: X (and the menu's Normal / Construction) switches a selected point to construction,
/// and again back; the point is drawn and saved as such, and the sketch origin is left alone.
#[test]
fn construction_switches_a_selected_point_and_the_menu_offers_it() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.point", json!({"point": [5, 5], "id": "guide"})).unwrap();
    h.settle();
    let is_construction = |h: &Harness, id: &str| {
        let sid = h.app.session.active_sketch.unwrap();
        let st = h.app.session.model.state();
        st.sketch(sid).unwrap().sketch.points.iter().find(|p| p.id == id).unwrap().construction
    };
    h.app.session.selection = vec![Sel::SketchPoint { id: "guide".into() }];
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    assert!(items.iter().any(|i| i.id == "sketch.construction"), "{:?}", items.iter().map(|i| i.id.clone()).collect::<Vec<_>>());
    crate::sketch_palette::toggle_construction(&mut h.app);
    assert!(is_construction(&h, "guide"));
    // The same key turns it back, and the origin alone is not a selection it acts on.
    crate::sketch_palette::toggle_construction(&mut h.app);
    assert!(!is_construction(&h, "guide"));
    h.app.session.selection = vec![Sel::SketchPoint { id: "origin".into() }];
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    assert!(!items.iter().any(|i| i.id == "sketch.construction"), "the origin is not offered Normal / Construction");
}

/// Sketch groups (#4069): Make Group from the ribbon or the right-click menu takes the selected
/// curves; a member's menu, the group's glyph and its Browser row open Group Properties, which sends
/// only what changed; the glyph's label names the group; the glyph is picked like a constraint
/// glyph (a click selects the members, a right-click opens the group's menu); a click on the glyph
/// or the row then Delete deletes the group whole, as the row's Delete Group does.
#[test]
fn groups_are_made_edited_ungrouped_and_deleted_from_the_ribbon_menu_glyph_and_browser() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.app.run("sketch.create", json!({"plane":"XY","name":"Groups"})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[20,0],[20,10],[0,10],[0,0]],"ids":["b1","b2","b3","b4"]})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    let curves = ["b1", "b2", "b3", "b4"];
    h.app.session.selection = curves.iter().map(|id| Sel::SketchCurve { id: (*id).into(), sketch: None }).collect();
    h.app.session.selection.push(Sel::SketchPoint { id: "b3.start".into() });
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let make = menu.iter().find(|item| item.id == "sketch.group.make").expect("two curves in no group offer Make Group");
    assert!(make.enabled && make.params.is_none() && make.icon == "c_group", "{make:?}");
    crate::context_menu::run_item(&mut h.app, make, egui::pos2(0.0, 0.0));
    let d = h.app.dialog.as_mut().expect("Make Group opens its window");
    assert_eq!(d.inputs[0].items.len(), 4, "the selected curves are the members");
    assert_eq!(d.inputs[1].items.len(), 1, "the selected point is the origin");
    match &mut d.kind {
        Kind::SketchModify(Mod::Group { name, free, show: false, editing: false }) => {
            *name = " Dove ".into();
            *free = true;
        }
        other => panic!("not Make Group: {other:?}"),
    }
    let d = h.app.dialog.clone().unwrap();
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds[0].0, "sketch.group.make");
    assert_eq!(cmds[0].1["curves"], json!(curves));
    assert_eq!((&cmds[0].1["scale"], &cmds[0].1["name"]), (&json!("free"), &json!("Dove")));
    assert!(cmds[0].1["origin"].is_string(), "{}", cmds[0].1);
    let made = h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
    let group = made["group"].as_str().unwrap().to_string();
    let corner = {
        let sk = h.app.session.doc.sketch(sid).unwrap();
        let at = |id: &str| sk.resolve_point(id).and_then(|i| sk.point(i)).unwrap();
        (at(made["origin"].as_str().unwrap()), at("b3.start"))
    };
    assert!(corner.0.dist(corner.1) < 1e-9, "the group's origin is on the picked point: {corner:?}");
    h.app.dialog = None;

    // A member's menu: Edit, Select and Ungroup, and no Make Group while a selected curve
    // is a member or the axis, nor for one curve.
    h.app.run("sketch.line", json!({"points":[[30,0],[30,10]],"ids":["lone"]})).unwrap();
    let axis = made["axis"].as_str().unwrap().to_string();
    for picked in [vec!["b2", "lone"], vec![axis.as_str(), "lone"], vec!["lone"]] {
        h.app.session.selection = picked.iter().map(|id| Sel::SketchCurve { id: (*id).into(), sketch: None }).collect();
        let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
        assert!(!menu.iter().any(|item| item.id == "sketch.group.make"), "no Make Group for {picked:?}");
    }
    h.app.run("edit.undo", json!({})).unwrap();
    h.app.session.selection = vec![Sel::SketchCurve { id: "b2".into(), sketch: None }];
    h.settle();
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    for id in ["ui.groupProperties", "ui.selectGroup", "sketch.group.ungroup"] {
        assert!(menu.iter().any(|item| item.id == id && item.enabled), "{id} in {:?}", menu.iter().map(|i| &i.id).collect::<Vec<_>>());
    }
    let select = menu.iter().find(|item| item.id == "ui.selectGroup").unwrap();
    crate::context_menu::run_item(&mut h.app, select, egui::pos2(0.0, 0.0));
    assert_eq!(h.app.session.selection.len(), 4, "Select Group selects every member");
    let edit = menu.iter().find(|item| item.id == "ui.groupProperties").unwrap();
    let before = h.app.session.doc.to_json();
    crate::context_menu::run_item(&mut h.app, edit, egui::pos2(0.0, 0.0));
    assert_eq!(h.app.session.doc.to_json(), before, "opening Group Properties commits nothing");
    let d = h.app.dialog.as_mut().expect("Group Properties opens its window");
    assert!(matches!(&d.kind, Kind::SketchModify(Mod::Group { name, free: true, show: false, editing: true }) if name == "Dove"), "{:?}", d.kind);
    assert_eq!(d.extra["group"], json!(group));
    d.inputs[0].items.retain(|sel| !matches!(sel, Sel::SketchCurve { id, .. } if id == "b4"));
    let d = h.app.dialog.clone().unwrap();
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds[0].0, "sketch.group.properties");
    assert_eq!((&cmds[0].1["group"], &cmds[0].1["remove"], &cmds[0].1["add"]), (&json!(group), &json!(["b4"]), &json!([])));
    // Applied, b4 stays in the sketch, no longer a member.
    h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
    {
        let sk = h.app.session.doc.sketch(sid).unwrap();
        let b = sk.groups.iter().find(|b| b.id == group).unwrap();
        assert!(sk.curve_index("b4").is_some() && !b.curves.iter().any(|c| c == "b4"), "{:?}", b.curves);
    }
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    // A member added while the window is open is not removed by its OK: only what it showed is.
    let mut d = h.app.dialog.clone().unwrap();
    d.extra.insert("members".into(), json!(["b1", "b2", "b3"]));
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!((&cmds[0].1["remove"], &cmds[0].1["add"]), (&json!([]), &json!([])), "b4 was added elsewhere and stays");
    h.app.dialog = None;

    // The glyph beside the group's origin opens Group Properties on a double-click.
    h.app.session.selection.clear();
    h.settle();
    let at = crate::scenario::handle_at(&format!("sketch:group-glyph:{group}")).expect("the group has a glyph");
    assert!(crate::sketch_group_canvas::double_click(&mut h.app, at));
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::SketchModify(Mod::Group { editing: true, .. }))));
    h.app.dialog = None;

    // Over the glyph, the label constraint glyphs show names the group, its scale and its curves.
    h.step(&json!({"move":{"handle":format!("sketch:group-glyph:{group}")}})).unwrap();
    h.frames(2);
    let chip = crate::scenario::rect_of("sketch:glyph_label").expect("the glyph shows its label");
    assert!(chip.width() > 0.0 && !chip.contains(at), "{chip:?} beside the glyph at {at:?}");
    let b = h.app.session.doc.sketch(sid).unwrap().groups.iter().find(|b| b.id == group).cloned().unwrap();
    {
        let _en = solidcraft_ui_text::scope("en");
        assert_eq!(crate::sketch_group_canvas::label(&b), "Dove (Free scale, 4 curves), double-click to edit");
    }

    // The glyph is picked like a constraint glyph: a click selects the members, a right-click
    // opens the group's menu, and with constraints filtered out of picking it is passed over.
    let glyph = format!("sketch:group-glyph:{group}");
    let members_selected = |h: &Harness| {
        h.app.session.selection.len() == curves.len()
            && h.app.session.selection.iter().all(|s| matches!(s, Sel::SketchCurve { id, .. } if curves.contains(&id.as_str())))
    };
    h.app.session.selection.clear();
    h.step(&json!({"click":{"handle":glyph}})).unwrap();
    assert!(members_selected(&h), "a click on the glyph selects the members: {:?}", h.app.session.selection);
    h.app.session.selection.clear();
    h.step(&json!({"click":{"handle":glyph},"button":"right"})).unwrap();
    let target = crate::context_menu::Target::SketchGroup { sketch: sid, group: group.clone() };
    assert!(h.app.viewport.context_menu.is_some() && h.app.menu.target == target, "the glyph opens the group's menu: {:?}", h.app.menu.target);
    crate::context_menu::close(&mut h.app);
    h.app.ui.pick_off = vec!["constraints".into()];
    h.step(&json!({"click":{"handle":glyph}})).unwrap();
    assert!(!members_selected(&h), "the pick filter for constraints passes the glyph over");
    h.app.ui.pick_off.clear();

    // A click on the glyph or on the Browser row selects the members, and Delete then deletes
    // the group with them and its axis, in one undoable step.
    h.frames(6);
    let row = format!("browser:sketch-group:{sid}:{group}");
    assert!(crate::scenario::handle_at(&row).is_some(), "the group is listed under its sketch");
    for handle in [&glyph, &row] {
        h.app.session.selection.clear();
        h.frames(3);
        h.step(&json!({"click":{"handle":handle}})).unwrap();
        assert!(members_selected(&h), "a click on {handle} selects the members");
        h.step(&json!({"key":"Delete"})).unwrap();
        h.frames(3);
        let sk = h.app.session.doc.sketch(sid).unwrap();
        assert!(sk.groups.is_empty(), "Delete after a click on {handle} deletes the group: {:?}", h.app.status);
        assert!(curves.iter().all(|c| sk.curve_index(c).is_none()), "and its members");
        assert!(sk.curve_index(&axis).is_none(), "and its axis");
        h.app.run("edit.undo", json!({})).unwrap();
        let sk = h.app.session.doc.sketch(sid).unwrap();
        assert_eq!(sk.groups.len(), 1, "undo brings the group back");
        assert!(curves.iter().chain([&axis.as_str()]).all(|c| sk.curve_index(c).is_some()), "with its members and axis");
    }

    // Members of two groups selected: the menu offers the first one's items once.
    h.app.run("sketch.line", json!({"points":[[40,0],[50,0]],"ids":["o1"]})).unwrap();
    h.app.run("sketch.group.make", json!({"curves":["o1"]})).unwrap();
    h.app.session.selection = ["b2", "o1"].iter().map(|id| Sel::SketchCurve { id: (*id).into(), sketch: None }).collect();
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let edits: Vec<_> = menu.iter().filter(|item| item.id == "ui.groupProperties").collect();
    assert_eq!(edits.len(), 1, "one Group Properties");
    assert_eq!(edits[0].params.as_ref().unwrap()["group"], json!(group));
    h.app.session.selection.clear();

    // The row's Delete Group deletes the group with its members and its axis.
    let target = crate::context_menu::Target::SketchGroup { sketch: sid, group: group.clone() };
    let items = crate::context_menu::items(&h.app, &target);
    let delete = items.iter().find(|item| item.id == "sketch.delete").expect("Delete Group");
    assert_eq!(delete.label, "Delete Group");
    crate::context_menu::run_item(&mut h.app, delete, egui::pos2(0.0, 0.0));
    let sk = h.app.session.doc.sketch(sid).unwrap();
    assert!(sk.groups.iter().all(|b| b.id != group), "Delete Group removes the group");
    assert!(curves.iter().all(|c| sk.curve_index(c).is_none()), "and its members");
    assert!(sk.curve_index(made["axis"].as_str().unwrap()).is_none(), "and its axis");
    assert_eq!(sk.groups.len(), 1, "the other group stays");
}

/// Sketch groups (#4069): a closed group is selected whole. A click on any of its curves or
/// points selects all its members; a window takes it when it takes every member and a crossing
/// box when it touches one. With a constraint tool running, a member's point is picked on its own,
/// as a reference to geometry outside the group; a constraint wholly inside the group is refused.
/// Edit Group Contents opens it from a member's menu, its Browser row's menu and a double-click on a
/// member; while it is open the Sketch Palette names it and its Close Group button closes it.
#[test]
fn a_closed_group_is_selected_whole_and_its_contents_are_edited_from_each_menu() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.app.run("sketch.create", json!({"plane":"XY","name":"Groups"})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[20,0],[20,10],[0,10],[0,0]],"ids":["b1","b2","b3","b4"],"infer":false})).unwrap();
    h.app.run("sketch.line", json!({"points":[[40,0],[40,10]],"ids":["lone"],"infer":false})).unwrap();
    let group = h.app.run("sketch.group.make", json!({"curves":["b1","b2","b3","b4"],"name":"Dove"})).unwrap()["group"].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    let members = ["b1", "b2", "b3", "b4"];
    let picked = |h: &Harness| -> Vec<String> {
        h.app
            .session
            .selection
            .iter()
            .filter_map(|s| match s {
                Sel::SketchCurve { id, .. } => Some(id.clone()),
                _ => None,
            })
            .collect()
    };
    let whole = |h: &Harness| members.iter().all(|m| picked(h).iter().any(|p| p == m)) && h.app.session.selection.len() == members.len();

    // A click on a member curve, or on a member point, selects the whole group.
    for at in [[5.0, 0.0, 0.0], [20.0, 10.0, 0.0], [10.0, 0.0, 0.0]] {
        h.app.session.selection.clear();
        h.step(&json!({"click":{"world":at}})).unwrap();
        assert!(whole(&h), "a click at {at:?} selects the whole group: {:?}", h.app.session.selection);
    }
    h.app.session.selection.clear();
    h.step(&json!({"click":{"world":[40, 3, 0]}})).unwrap();
    assert_eq!(picked(&h), ["lone"], "a curve outside the group is picked alone");

    // A window takes the group only with every member inside it; a crossing box takes it whole.
    h.app.session.selection.clear();
    h.step(&json!({"drag":[{"world":[-5,-5,0]},{"world":[12,15,0]}]})).unwrap();
    assert!(!picked(&h).iter().any(|p| members.contains(&p.as_str())), "a window over part of the group takes none of it: {:?}", picked(&h));
    h.app.session.selection.clear();
    h.step(&json!({"drag":[{"world":[-5,-5,0]},{"world":[25,15,0]}]})).unwrap();
    assert!(members.iter().all(|m| picked(&h).iter().any(|p| p == m)), "a window round it takes it: {:?}", picked(&h));
    h.app.session.selection.clear();
    h.step(&json!({"drag":[{"world":[15,15,0]},{"world":[5,-5,0]}]})).unwrap();
    assert!(members.iter().all(|m| picked(&h).iter().any(|p| p == m)), "a crossing box over part of it takes it whole: {:?}", picked(&h));
    h.app.session.selection.clear();

    // With Coincident running, a member's point is picked on its own: the group's corner goes onto
    // the line outside it.
    h.app.start("sketch.constraint.coincident");
    h.step(&json!({"click":{"world":[20, 10, 0]}})).unwrap();
    h.step(&json!({"click":{"world":[40, 3, 0]}})).unwrap();
    {
        let sk = h.app.session.doc.sketch(sid).unwrap();
        let corners: Vec<usize> = sk.groups[0].points.iter().filter_map(|(p, _)| sk.point_index(p)).collect();
        assert!(
            sk.constraints.iter().any(|c| c.kind.indices().0.iter().any(|p| corners.contains(p)) && !sk.is_held(&c.id)),
            "a constraint from a member point to the line outside: {:?} ({:?})",
            sk.constraints,
            h.app.status
        );
    }
    h.step(&json!({"key":"Escape"})).unwrap();
    h.app.tool = None;
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    let inside = h.app.run("sketch.constraint.parallel", json!({"a":"b1","b":"b3"})).unwrap_err();
    assert!(inside.contains("Edit Group Contents"), "{inside}");

    let open = |h: &Harness| h.app.session.doc.sketch(sid).unwrap().groups.iter().find(|b| b.id == group).is_some_and(|b| b.is_open());
    // A member's menu: Edit Group Contents, then Close Group while it is open.
    h.app.session.selection = members.iter().map(|id| Sel::SketchCurve { id: (*id).into(), sketch: None }).collect();
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let contents = menu.iter().find(|i| i.id == "ui.editContents" && i.enabled).expect("a member's menu offers Edit Group Contents");
    crate::context_menu::run_item(&mut h.app, contents, egui::pos2(0.0, 0.0));
    assert!(open(&h), "{:?}", h.app.status);
    h.app.session.selection = vec![Sel::SketchCurve { id: "b1".into(), sketch: None }];
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    assert!(menu.iter().any(|i| i.id == "ui.groupProperties" && !i.enabled), "Group Properties waits for the group to close");
    let close = menu.iter().find(|i| i.id == "ui.closeGroup" && i.enabled).expect("Close Group while it is open");
    crate::context_menu::run_item(&mut h.app, close, egui::pos2(0.0, 0.0));
    assert!(!open(&h), "{:?}", h.app.status);

    // The Browser row's menu opens it; the Sketch Palette names it, and its button closes it.
    let row = crate::context_menu::items(&h.app, &crate::context_menu::Target::SketchGroup { sketch: sid, group: group.clone() });
    let contents = row.iter().find(|i| i.id == "ui.editContents" && i.enabled).expect("the row's menu offers Edit Group Contents");
    crate::context_menu::run_item(&mut h.app, contents, egui::pos2(0.0, 0.0));
    assert!(open(&h));
    h.frames(4);
    assert!(crate::scenario::rect_of("sketch_palette:open_group").is_some_and(|r| r.width() > 0.0), "the palette names the open group");
    // A double-click on the open group's glyph opens nothing: Group Properties waits for Close Group.
    if let Some(at) = crate::scenario::handle_at(&format!("sketch:group-glyph:{group}")) {
        crate::sketch_group_canvas::double_click(&mut h.app, at);
    }
    assert!(h.app.dialog.is_none(), "no Group Properties while the group is open");
    // While it is open, a member is picked on its own.
    h.app.session.selection.clear();
    h.step(&json!({"click":{"world":[5, 0, 0]}})).unwrap();
    assert_eq!(picked(&h), ["b1"], "a member of the open group is picked alone");
    h.step(&json!({"click":{"handle":"sketch_palette:close_group"}})).unwrap();
    assert!(!open(&h), "Close Group in the palette closes it: {:?}", h.app.status);

    // A double-click on a member opens it.
    h.app.session.selection.clear();
    h.frames(30);
    h.step(&json!({"click":{"world":[5, 0, 0]},"double":true})).unwrap();
    assert!(open(&h), "a double-click on a member opens Edit Group Contents: {:?}", h.app.status);
    h.app.run("sketch.group.close", json!({})).unwrap();
}

/// Text in a sketch group (#34470): selecting standalone text offers Make Group (including via its
/// filled profile), a closed group hides Edit Text / Explode Text and text handles and opens Edit
/// Group Contents on double-click, and opening Edit Group Contents restores text editing.
#[test]
fn grouped_text_offers_make_group_hides_text_edits_while_closed_and_opens_contents_on_double_click() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY","name":"TextGroup"})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    let txt = h.app.run("sketch.text", json!({"at":[0,0],"text":"AB","height":10})).unwrap();
    let first_curve = txt["curves"][0].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();

    // Selecting standalone text curve offers Make Group alongside Edit Text.
    h.app.session.selection = vec![Sel::SketchCurve { id: first_curve.clone(), sketch: None }];
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    assert!(menu.iter().any(|i| i.id == "sketch.group.make" && i.enabled), "standalone text offers Make Group");
    assert!(menu.iter().any(|i| i.id == "sketch.edit_text" && i.enabled), "standalone text offers Edit Text");

    // Selecting a text profile and invoking Make Group from selection groups the whole text.
    let profile_index = {
        let state = h.app.session.model.state();
        let ss = state.sketch(sid).unwrap();
        ss.profiles
            .iter()
            .position(|p| p.outer_curves.iter().any(|id| ss.sketch.curve_index(id).is_some_and(|ci| ss.sketch.is_text_curve(ci))))
            .expect("text profile")
    };
    h.app.session.selection = vec![Sel::Profile { sketch: sid, index: profile_index }];
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let make = menu.iter().find(|i| i.id == "sketch.group.make" && i.enabled).expect("text profile offers Make Group");
    crate::context_menu::run_item(&mut h.app, make, egui::pos2(0.0, 0.0));
    let d = h.app.dialog.clone().expect("Make Group opens its dialog for a text profile");
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds[0].0, "sketch.group.make");
    let made = h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
    let group = made["group"].as_str().unwrap().to_string();
    h.app.dialog = None;
    h.settle();

    // Closed group: selecting a text curve or text profile offers group actions and hides Edit Text / Explode Text.
    for sel in [vec![Sel::SketchCurve { id: first_curve.clone(), sketch: None }], vec![Sel::Profile { sketch: sid, index: profile_index }]] {
        h.app.session.selection = sel;
        let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
        assert!(menu.iter().any(|i| i.id == "ui.editContents" && i.enabled), "closed text group offers Edit Group Contents");
        assert!(!menu.iter().any(|i| i.id == "sketch.edit_text"), "closed text group hides Edit Text");
        assert!(!menu.iter().any(|i| i.id == "sketch.break_link"), "closed text group hides Explode Text");
    }

    // Double-clicking a grouped text curve opens Edit Group Contents rather than Edit Text.
    let click_world = {
        let state = h.app.session.model.state();
        let ss = state.sketch(sid).unwrap();
        let ci = ss.sketch.curve_index(&first_curve).unwrap();
        let pts = ss.sketch.curves[ci].kind.point_ids();
        let p = ss.sketch.point(pts[0]).unwrap();
        let w = ss.plane.to_world(p);
        [w.x, w.y, w.z]
    };
    h.app.session.selection.clear();
    h.frames(30);
    h.step(&json!({"click":{"world":click_world},"double":true})).unwrap();
    let is_open = h.app.session.doc.sketch(sid).unwrap().groups.iter().find(|g| g.id == group).is_some_and(|g| g.is_open());
    assert!(is_open, "double-click on closed grouped text opens Edit Group Contents: {:?}", h.app.status);
    assert!(h.app.dialog.is_none(), "double-click on closed grouped text does not open Edit Text");

    // While open, selecting the text curve restores Edit Text and Explode Text.
    h.app.session.selection = vec![Sel::SketchCurve { id: first_curve, sketch: None }];
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    assert!(menu.iter().any(|i| i.id == "sketch.edit_text" && i.enabled), "open group restores Edit Text");
    assert!(menu.iter().any(|i| i.id == "sketch.break_link" && i.enabled), "open group restores Explode Text");
    h.app.run("sketch.group.close", json!({})).unwrap();
}

/// Sketch groups (#4069): a closed group hides the constraints and dimensions it holds by
/// default, so a held dimension's text and a held constraint's glyph are neither drawn nor picked
/// and leave their places free. The group's menu shows them (faded) and hides them again, in
/// undoable steps; Group Properties's checkbox sets the same choice, and Make Group's is off unless
/// ticked. An open group's constraints drive, and show whatever the choice.
#[test]
fn a_closed_group_hides_its_constraints_and_dimensions_until_shown() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY","name":"Groups"})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[40,0],[40,20],[0,20],[0,0]],"ids":["b1","b2","b3","b4"],"infer":false})).unwrap();
    h.app.run("sketch.line", json!({"points":[[60,0],[60,20]],"ids":["lone"],"infer":false})).unwrap();
    let dimension = |h: &mut Harness, line: &str, value: f64| {
        let param = h.app.run("sketch.dimension", json!({"entities":[line],"value":value})).unwrap()["param"].as_str().unwrap().to_string();
        let sk = h.app.session.doc.sketch(sid).unwrap();
        sk.constraints.iter().find(|c| c.param.as_deref() == Some(param.as_str())).unwrap().id.clone()
    };
    let held_dim = dimension(&mut h, "b1", 40.0);
    let lone_dim = dimension(&mut h, "lone", 20.0);
    let held_glyph = h.app.run("sketch.constraint.horizontal_vertical", json!({"line":"b3","mode":"horizontal"})).unwrap()["constraint"]
        .as_str()
        .unwrap()
        .to_string();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    h.frames(3);
    let text_of = |id: &str| crate::dim_view::text_rects().into_iter().find(|(d, _)| d == id).map(|(_, r)| r.center());
    let glyph_of = |id: &str| crate::sketch_tools::glyph_positions().into_iter().find(|(g, _)| g == id).map(|(_, p)| p);
    let text = text_of(&held_dim).expect("the dimension shows before the group is made");
    let glyph = glyph_of(&held_glyph).expect("the horizontal shows before the group is made");

    // Make Group's checkbox is off unless ticked.
    h.app.session.selection = ["b1", "b2", "b3", "b4"].iter().map(|id| Sel::SketchCurve { id: (*id).into(), sketch: None }).collect();
    h.app.start("sketch.group.make");
    let d = h.app.dialog.clone().expect("Make Group opens its window");
    assert!(matches!(&d.kind, Kind::SketchModify(Mod::Group { show: false, editing: false, .. })), "{:?}", d.kind);
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert!(cmds[0].1.get("show_constraints").is_none(), "{}", cmds[0].1);
    let group = h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap()["group"].as_str().unwrap().to_string();
    h.app.dialog = None;
    h.app.tool = None;
    h.app.session.selection.clear();
    let shows = |h: &Harness| h.app.session.doc.sketch(sid).unwrap().groups.iter().find(|b| b.id == group).map(|b| b.show_held);
    let hidden = |h: &mut Harness| {
        h.frames(3);
        assert!(text_of(&held_dim).is_none() && crate::dim_view::hit(text) != Some(held_dim.clone()), "the held dimension is not drawn or picked");
        assert!(glyph_of(&held_glyph).is_none() && crate::sketch_tools::glyph_at(glyph).is_none(), "the held glyph is not drawn or picked");
        assert!(text_of(&lone_dim).is_some(), "a dimension outside the group still shows");
    };
    let shown = |h: &mut Harness| {
        h.frames(3);
        assert!(text_of(&held_dim).is_some(), "the held dimension shows");
        assert!(glyph_of(&held_glyph).is_some(), "the held glyph shows");
    };
    assert_eq!(shows(&h), Some(false));
    hidden(&mut h);

    // The group's menu (its Browser row's and its glyph's; a member's has the same items) shows
    // them and hides them again.
    let target = crate::context_menu::Target::SketchGroup { sketch: sid, group: group.clone() };
    let toggle = |h: &Harness| {
        crate::context_menu::items(&h.app, &target).into_iter().find(|i| i.id == "sketch.group.properties").expect("the group's menu has the toggle")
    };
    let show = toggle(&h);
    assert!(show.enabled && show.label == "Show Constraints and Dimensions", "{show:?}");
    assert_eq!(show.params, Some(json!({"sketch": sid, "group": group, "show_constraints": true})));
    h.app.session.selection = vec![Sel::SketchCurve { id: "b2".into(), sketch: None }];
    let member = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    assert!(member.iter().any(|i| i.id == "sketch.group.properties" && i.params == show.params), "a member's menu has it too");
    h.app.session.selection.clear();
    crate::context_menu::run_item(&mut h.app, &show, egui::pos2(0.0, 0.0));
    assert_eq!(shows(&h), Some(true), "{:?}", h.app.status);
    shown(&mut h);
    let hide = toggle(&h);
    assert_eq!(hide.label, "Hide Constraints and Dimensions");
    crate::context_menu::run_item(&mut h.app, &hide, egui::pos2(0.0, 0.0));
    assert_eq!(shows(&h), Some(false));
    hidden(&mut h);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(shows(&h), Some(true), "undo shows them again");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(shows(&h), Some(false));

    // Group Properties's checkbox.
    assert!(crate::sketch_modify_ui::edit_group(&mut h.app, &group));
    h.frames(3);
    let label = solidcraft_ui_text::tr("ui.group_show_constraints");
    h.step(&json!({"click":{"handle":format!("dialog:{label}")}})).unwrap();
    let d = h.app.dialog.clone().expect("Group Properties is open");
    assert!(matches!(&d.kind, Kind::SketchModify(Mod::Group { show: true, editing: true, .. })), "the checkbox ticks: {:?}", d.kind);
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!((cmds[0].0.as_str(), &cmds[0].1["show_constraints"]), ("sketch.group.properties", &json!(true)));
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    h.settle();
    assert_eq!(shows(&h), Some(true), "OK shows them: {:?}", h.app.status);
    shown(&mut h);
    h.app.run("sketch.group.properties", json!({"group": group, "show_constraints": false})).unwrap();
    hidden(&mut h);

    // An open group's constraints drive and show, hidden or not once it closes.
    h.app.run("sketch.group.open", json!({"group": group})).unwrap();
    shown(&mut h);
    assert_eq!(shows(&h), Some(false));
    h.app.run("sketch.group.close", json!({})).unwrap();
    hidden(&mut h);
}

/// A drawing tool started over an open sketch window closes it: the window kept the keyboard,
/// so typing a size did nothing and Tab walked the window's buttons instead of the boxes.
#[test]
fn starting_a_drawing_tool_closes_the_open_sketch_window() {
    let mut h = line_and_circle();
    let before = curve_ids(&h).len();
    h.step(&json!({"start": "sketch.mirror"})).unwrap();
    assert!(h.app.dialog.is_some());
    h.step(&json!({"start": "sketch.rectangle.two_point"})).unwrap();
    assert!(h.app.dialog.is_none(), "the Mirror window is closed");
    h.step(&json!({"click": {"sketch": [40, 40]}})).unwrap();
    h.step(&json!({"move": {"sketch": [55, 48]}})).unwrap();
    h.step(&json!({"text": "20"})).unwrap();
    h.step(&json!({"key": "Tab"})).unwrap();
    h.step(&json!({"text": "30"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert_eq!(curve_ids(&h).len(), before + 4, "the typed rectangle is drawn");
    let sid = h.app.session.active_sketch.unwrap();
    let state = h.app.session.model.state();
    let sk = &state.sketch(sid).unwrap().sketch;
    let ends: Vec<_> =
        sk.curves[before..].iter().filter_map(|c| c.kind.ends()).filter_map(|(a, b)| Some([sk.point(a)?, sk.point(b)?])).flatten().collect();
    let span = |values: Vec<f64>| values.iter().copied().fold(f64::MIN, f64::max) - values.iter().copied().fold(f64::MAX, f64::min);
    let (x, y) = (span(ends.iter().map(|p| p.x).collect()), span(ends.iter().map(|p| p.y).collect()));
    assert!((x - 20.0).abs() < 1e-6 && (y - 30.0).abs() < 1e-6, "typed 20 by 30, drawn {x} by {y}");
}

/// #25647: with Direction or Direction 2 active in Sketch Rectangular Pattern, clicking a
/// straight sketch line (even near a point or adjacent arc) or an origin axis (even inside a
/// closed profile) fills Direction / Direction 2 instead of adding to Entities, and an explicit
/// Direction activation never silently diverts rejected clicks into Entities.
#[test]
fn rectangular_pattern_direction_picks_never_fall_into_entities() {
    let mut h = Harness::new();
    h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    // Closed rectangle straddling the Y axis, with a straight line on y = 0 and a straight right
    // edge at x = 15, plus an arc ending on that right edge and a circle on the left to pattern.
    h.app.run("sketch.rectangle.two_point", json!({"p0": [-15, 0], "p1": [15, 30]})).unwrap();
    let arc = h.app.run("sketch.arc.three_point", json!({"start": [15, 25], "end": [15, 5], "through": [11, 15]})).unwrap()["curves"][0]
        .as_str()
        .unwrap()
        .to_owned();
    let circle = h.app.run("sketch.circle.center", json!({"center": [-28, 15], "radius": 4})).unwrap()["curves"][0].as_str().unwrap().to_owned();
    h.settle();
    let sketch = h.app.session.active_sketch.unwrap();
    let line_id = |h: &Harness, check: fn((f64, f64), (f64, f64)) -> bool| {
        let st = h.app.session.model.state();
        let sk = &st.sketch(sketch).unwrap().sketch;
        sk.curves
            .iter()
            .find(|c| {
                matches!(
                    c.kind,
                    solidcraft_engine::sketch::CurveKind::Line { a, b }
                        if check((sk.points[a].pos.x, sk.points[a].pos.y), (sk.points[b].pos.x, sk.points[b].pos.y))
                )
            })
            .unwrap()
            .id
            .clone()
    };
    let right_line = line_id(&h, |a, b| (a.0 - 15.0).abs() < 1e-6 && (b.0 - 15.0).abs() < 1e-6);
    let bottom_line = line_id(&h, |a, b| a.1.abs() < 1e-6 && b.1.abs() < 1e-6);

    h.step(&json!({"start": "sketch.pattern.rectangular"})).unwrap();
    h.step(&json!({"click": {"sketch": [-32, 15]}})).unwrap();
    let entity = Sel::SketchCurve { id: circle.clone(), sketch: None };
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![entity.clone()]);

    // Explicitly click the Direction field.
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:Direction"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1);
    assert!(h.app.dialog.as_ref().unwrap().awaiting_pick);

    // While Direction explicitly awaits a pick, clicking a non-straight curve or profile must not
    // silently add it to Entities.
    h.step(&json!({"click": {"sketch": [11, 15]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![entity.clone()], "arc {arc} must not be added to Entities while awaiting Direction");
    assert!(d.inputs[1].items.is_empty());
    assert_eq!(d.active, 1);

    // Clicking the right line right at the arc's endpoint (where a SketchPoint, the arc, and
    // the straight line are all under the cursor) fills Direction with the straight line.
    h.step(&json!({"click": {"sketch": [15, 5]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![entity.clone()], "Entities must remain unchanged");
    assert_eq!(d.inputs[1].items, vec![Sel::SketchCurve { id: right_line, sketch: None }]);
    assert_eq!(d.active, 2, "picking Direction advances to Direction 2");

    // Direction 2 is now active (without awaiting_pick): clicking the Y origin axis inside the
    // closed rectangle profile must pick the Y axis for Direction 2 instead of adding the profile
    // to Entities.
    h.step(&json!({"click": {"sketch": [0, 15]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![entity.clone()], "profile under origin axis must not be added to Entities");
    assert_eq!(d.inputs[2].items, vec![Sel::Axis { name: "Y".into(), feature: None }]);

    // Explicitly activate Direction 2 and click the bottom sketch line right at the origin point:
    // Direction 2 updates to that line and Entities stays untouched.
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:Direction 2"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 2);
    h.step(&json!({"click": {"sketch": [0, 0]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![entity], "origin point on line must not be added to Entities");
    assert_eq!(d.inputs[2].items, vec![Sel::SketchCurve { id: bottom_line, sketch: None }]);
}

/// #27166: at high zoom the offset arrow's tip leaves the viewport. The field used to hang from
/// the tip and get clamped to a viewport edge, under the floating controls and out of reach; it
/// now stays at the arrow's base, over the geometry being offset.
#[test]
fn offset_field_stays_by_its_base_when_the_tip_leaves_the_view() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[-5,-0.185],"p1":[5,0.185]})).unwrap();
    h.settle();
    // Zoom in hard: the default 2 mm offset then reaches far past the viewport.
    h.call("ui.camera", json!({"target":[0,0,0],"distance":1.0}));
    h.settle();
    h.step(&json!({"start":"sketch.offset"})).unwrap();
    h.step(&json!({"click":{"sketch":[0,-0.185]}})).unwrap();
    h.settle();

    // The repro's shape: at this zoom a 2 mm arrow leaves the viewport on either side, while
    // the base stays on-screen.
    let view = h.app.viewport.rect.expect("viewport rect");
    let proj = crate::viewport::projection(&h.app, view);
    let v3 = |x: f64, y: f64, z: f64| solidcraft_engine::kernel::api::Vec3::new(x, y, z);
    let base = proj.to_screen(v3(0.0, -0.185, 0.0)).expect("base projects");
    assert!(view.contains(base), "the repro needs the arrow base on-screen, got {base:?} in {view:?}");
    for side in [-2.0, 2.0] {
        let tip = proj.to_screen(v3(0.0, -0.185 + side, 0.0)).expect("tip projects");
        assert!(!view.contains(tip), "the repro needs a 2 mm arrow to leave the viewport, got {tip:?} in {view:?}");
    }

    // The field stays inside the view, by the base it offsets from.
    let field = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the distance field");
    assert!(view.contains_rect(field), "the field must stay inside the viewport: {field:?} in {view:?}");
    assert!(field.expand(150.0).contains(base), "the field must stay by the arrow's base, not at a clamped viewport edge: {field:?}, base {base:?}");
}

/// #29270: Mirror sends a construction axis by its id. With two axes named Guide, at x = 0 and
/// x = 30, the second one picked is the line the copy goes across, not the first of that name.
#[test]
fn mirror_takes_the_picked_one_of_two_construction_axes_of_a_name() {
    let mut h = Harness::new();
    h.app.run("construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 10, 0]}, "name": "Guide"})).unwrap();
    h.app.run("construct.axis.two_points", json!({"a": {"point": [30, 0, 0]}, "b": {"point": [30, 10, 0]}, "name": "Guide"})).unwrap();
    let ids: Vec<u64> = h.app.session.doc.features.iter().filter(|f| f.name == "Guide").map(|f| f.id).collect();
    assert_eq!(ids.len(), 2, "two axes share the name");
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[10, 3], [15, 8]], "ids": ["source"]})).unwrap();
    h.app.start("sketch.mirror");
    h.frames(1);
    let d = h.app.dialog.as_mut().expect("the dialog");
    d.inputs[0].items = vec![Sel::SketchCurve { id: "source".into(), sketch: None }];
    d.inputs[1].items = vec![Sel::Axis { name: "Guide".into(), feature: Some(ids[1]) }];
    let (command, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    h.app.dialog = None;
    assert_eq!((command.as_str(), &params["line"]), ("sketch.mirror", &json!({"axis": ids[1].to_string()})));
    let out = h.app.run(&command, params).unwrap();
    let copy = out["curves"][0].as_str().unwrap().to_string();
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    let at = |id: &str| sk.point(sk.resolve_point(id).unwrap()).unwrap();
    // (10, 3) and (15, 8) across x = 30: (50, 3) and (45, 8).
    let (a, b) = (at(&format!("{copy}.end")), at(&format!("{copy}.start")));
    assert!(a.dist(cad_values::Vec2::new(50.0, 3.0)) < 1e-6 && b.dist(cad_values::Vec2::new(45.0, 8.0)) < 1e-6, "{a:?} {b:?}");
}

/// With every row a stop, Shift+Down from one group's Browser row to the next selects the members
/// of both groups, as a Shift range over bodies selects every body in it (#30934).
#[test]
fn shift_down_over_group_rows_selects_the_members_of_every_group_in_the_range() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.app.run("sketch.create", json!({"plane":"XY","name":"Groups"})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[10,0]],"ids":["g1"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[20,0],[30,0]],"ids":["g2"]})).unwrap();
    h.app.run("sketch.group.make", json!({"curves":["g1"]})).unwrap();
    h.app.run("sketch.group.make", json!({"curves":["g2"]})).unwrap();
    h.frames(6);
    let groups: Vec<String> = h.app.session.doc.sketch(sid).unwrap().groups.iter().map(|g| g.id.clone()).collect();
    assert_eq!(groups.len(), 2, "two groups");
    let curves = |h: &Harness| {
        let mut ids: Vec<String> = h
            .app
            .session
            .selection
            .iter()
            .filter_map(|s| match s {
                Sel::SketchCurve { id, .. } => Some(id.clone()),
                _ => None,
            })
            .collect();
        ids.sort();
        ids
    };
    h.step(&json!({"click":{"handle":format!("browser:sketch-group:{sid}:{}", groups[0])}})).unwrap();
    h.frames(3);
    assert_eq!(curves(&h), ["g1"], "a click selects the first group's members");
    h.step(&json!({"key":"ArrowDown","shift":true})).unwrap();
    h.frames(3);
    assert_eq!(curves(&h), ["g1", "g2"], "Shift+Down takes both groups' members");
    h.step(&json!({"key":"ArrowUp"})).unwrap();
    h.frames(3);
    assert_eq!(curves(&h), ["g1"], "a plain key selects the one group's members");
}

/// A sketch on XY in a design in `units`, seen from the top, holding a line below the spline
/// through `points`: the harness and the two curves' ids, the line's first.
fn line_and_spline(units: &str, points: serde_json::Value) -> (Harness, String, String) {
    let mut h = Harness::new();
    h.app.home.open = false;
    if units != "mm" {
        h.app.run("document.units", json!({ "units": units })).unwrap();
    }
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    let line = h.app.run("sketch.line", json!({"points": [[0, -10], [50, -10]], "infer": false})).unwrap()["curves"][0].as_str().unwrap().to_owned();
    let spline = h.app.run("sketch.spline.fit_point", json!({ "points": points })).unwrap()["curves"][0].as_str().unwrap().to_owned();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    (h, line, spline)
}

/// Two sine periods, 50 mm long and 5 mm high, through 201 points: `sketch.spline.rebuild` makes
/// it with 27 control points within 0.01 mm (the engine's own test).
fn traced_wave() -> serde_json::Value {
    let points: Vec<[f64; 2]> =
        (0..=200).map(|i| [f64::from(i) * 0.25, 5.0 * (4.0 * std::f64::consts::PI * f64::from(i) / 200.0).det_sin()]).collect();
    json!(points)
}

/// Fill the open Rebuild Spline window.
fn fill_rebuild(h: &mut Harness, tolerance_text: &str, points_text: &str, degree_choice: usize) {
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::SketchModify(Mod::RebuildSpline { tolerance, points, degree })) => {
            *tolerance = tolerance_text.into();
            *points = points_text.into();
            *degree = degree_choice;
        }
        other => panic!("not the Rebuild Spline window: {other:?}"),
    }
}

/// The control points and the degree of the spline `id`; `None` for a spline drawn through points.
fn control_points(h: &Harness, id: &str) -> Option<(usize, u8)> {
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    match &sk.curves[sk.curve_index(id).unwrap()].kind {
        solidcraft_engine::sketch::CurveKind::Spline { pts, control: true, degree, .. } => Some((pts.len(), *degree)),
        _ => None,
    }
}

/// #34065: the Rebuild Spline window sends only what was typed. An empty tolerance or an empty
/// number of points is left out, as is a degree nobody chose; with both empty, or a value the
/// command would refuse, the window says so itself.
#[test]
fn rebuild_spline_sends_only_the_values_typed() {
    let (mut h, _, spline) = line_and_spline("mm", json!([[0, 0], [20, 10], [40, 0]]));
    h.app.session.selection = vec![Sel::SketchCurve { id: spline.clone(), sketch: None }];
    h.app.start("sketch.spline.rebuild");
    let sent = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap());
    let command = |params| Ok(vec![("sketch.spline.rebuild".to_string(), params)]);
    assert_eq!(sent(&h), command(json!({"curve": spline, "tolerance": 0.01})), "a new window asks for as few points as 0.01 mm allows");
    for (tolerance, points, degree, params) in [
        ("0.5", "", 0, json!({"curve": spline, "tolerance": 0.5})),
        ("", "8", 0, json!({"curve": spline, "points": 8})),
        ("0.1 mm", " 2 * 6 ", 5, json!({"curve": spline, "tolerance": 0.1, "points": 12, "degree": 5})),
    ] {
        fill_rebuild(&mut h, tolerance, points, degree);
        assert_eq!(sent(&h), command(params), "{tolerance:?} {points:?} {degree}");
    }
    for (tolerance, points, says) in [
        ("", " ", "Type a tolerance, a number of points, or both"),
        ("0", "", "Tolerance must be from 0.0001 mm to 10 mm"),
        ("11", "", "Tolerance must be from 0.0001 mm to 10 mm"),
        ("", "1", "Points must be a whole number from 2 to 500"),
        ("", "501", "Points must be a whole number from 2 to 500"),
        ("0.01", "7.5", "Points must be a whole number from 2 to 500"),
    ] {
        fill_rebuild(&mut h, tolerance, points, 0);
        assert_eq!(sent(&h), Err(says.to_string()), "{tolerance:?} {points:?}");
    }
    h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
    fill_rebuild(&mut h, "0.01", "", 0);
    assert_eq!(sent(&h), Err("Select the spline to rebuild first".to_string()));
}

/// #34065: Rebuild Spline takes splines only. A line selected before the window opened is left
/// out, and a click on it picks nothing; a click on the spline does.
#[test]
fn rebuild_spline_picks_splines_only() {
    let (mut h, line, spline) = line_and_spline("mm", json!([[0, 0], [20, 10], [40, 0]]));
    h.app.session.selection = vec![Sel::SketchCurve { id: line, sketch: None }];
    h.app.start("sketch.spline.rebuild");
    h.settle();
    let picks = |h: &Harness| h.app.dialog.as_ref().expect("the window stays open").inputs[0].items.clone();
    assert!(picks(&h).is_empty(), "a line is no spline: {:?}", picks(&h));
    h.step(&json!({"click": {"sketch": [25, -10]}})).unwrap();
    assert!(picks(&h).is_empty(), "a click on the line picks nothing: {:?}", picks(&h));
    let on_spline = {
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        sk.exact_segs(sk.curve_index(&spline).unwrap()).unwrap()[0].point_at(0.5)
    };
    h.step(&json!({"click": {"sketch": [on_spline.x, on_spline.y]}})).unwrap();
    assert_eq!(picks(&h), vec![Sel::SketchCurve { id: spline, sketch: None }]);
}

/// #34065: a selection box over a line and a spline puts only the spline in the Spline row, and a
/// box over the line alone leaves the row as it is.
#[test]
fn rebuild_spline_takes_only_splines_from_a_selection_box() {
    let (mut h, line, spline) = line_and_spline("mm", json!([[0, 0], [20, 10], [40, 0]]));
    h.app.start("sketch.spline.rebuild");
    let [line, spline] = [line, spline].map(|id| Sel::SketchCurve { id, sketch: None });
    let mut d = h.app.dialog.take().unwrap();
    d.take_box(&h.app.session, vec![line.clone()], false);
    assert!(d.inputs[0].items.is_empty(), "a line is no spline: {:?}", d.inputs[0].items);
    d.take_box(&h.app.session, vec![line.clone(), spline.clone()], false);
    assert_eq!(d.inputs[0].items, std::slice::from_ref(&spline));
    for add in [false, true] {
        d.take_box(&h.app.session, vec![line.clone()], add);
        assert_eq!(d.inputs[0].items, std::slice::from_ref(&spline), "add: {add}");
    }
}

/// #34065: dragging the Points label changes it by whole points, never to a fraction the command
/// would refuse.
#[test]
fn rebuild_spline_points_stay_whole_when_the_label_is_dragged() {
    let (mut h, _, spline) = line_and_spline("mm", json!([[0, 0], [20, 10], [40, 0]]));
    h.app.session.selection = vec![Sel::SketchCurve { id: spline, sketch: None }];
    h.app.start("sketch.spline.rebuild");
    fill_rebuild(&mut h, "", "8", 0);
    h.settle();
    for (dx, expected) in [(40.0, "12"), (-33.0, "9")] {
        let label = crate::scenario::rect_of("dialog:label:ui.points").expect("the Points label").center();
        h.step(&json!({"drag": [[label.x, label.y], [label.x + dx, label.y]], "steps": 8})).unwrap();
        h.frames(3);
        match &h.app.dialog.as_ref().expect("the window stays open").kind {
            Kind::SketchModify(Mod::RebuildSpline { points, tolerance, .. }) => {
                assert_eq!((points.as_str(), tolerance.as_str()), (expected, ""), "dragged by {dx}");
            }
            other => panic!("not the Rebuild Spline window: {other:?}"),
        }
    }
}

/// #34065: the distance belongs to the values it was worked out for. As soon as a value differs
/// from the previewed one it is gone, before the next preview is in, and it is back with them.
#[test]
fn rebuild_spline_drops_the_distance_when_a_value_changes() {
    let (mut h, _, spline) = line_and_spline("mm", traced_wave());
    h.app.session.selection = vec![Sel::SketchCurve { id: spline, sketch: None }];
    h.app.start("sketch.spline.rebuild");
    h.frames_after_preview(4);
    let note = |h: &Harness| crate::sketch_modify_ui::rebuild_note(&h.app, h.app.dialog.as_ref().unwrap());
    let first = note(&h).expect("the distance");
    for (tolerance, points, degree) in [("0.5", "", 0), ("", "8", 0), ("0.01", "40", 0), ("0.01", "", 5)] {
        fill_rebuild(&mut h, tolerance, points, degree);
        assert!(h.app.preview.report.is_some(), "the last reply is still there");
        assert_eq!(note(&h), None, "{tolerance:?} {points:?} {degree}: not the distance for these values");
    }
    fill_rebuild(&mut h, "0.01", "", 0);
    assert_eq!(note(&h), Some(first.clone()));
    fill_rebuild(&mut h, "", "8", 0);
    h.frames_after_preview(4);
    let second = note(&h).expect("the distance for 8 points");
    assert!(second.starts_with("8 control points") && second != first, "{second}");
}

/// #34065: a dimension on an inner fit point goes with that point. The window says how many go
/// before OK, the status line says it after, and its Undo button brings the dimension back.
#[test]
fn rebuild_spline_says_how_many_constraints_and_dimensions_go() {
    let (mut h, _, spline) = line_and_spline("mm", traced_wave());
    let constraints = |h: &Harness| {
        let state = crate::open_meshing::session_world(&h.app.session);
        state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.constraints.len()
    };
    let inner = {
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        match &sk.curves[sk.curve_index(&spline).unwrap()].kind {
            solidcraft_engine::sketch::CurveKind::Spline { pts, .. } => sk.points[pts[100]].id.clone(),
            other => panic!("not a spline: {other:?}"),
        }
    };
    let free = constraints(&h);
    h.app.run("sketch.dimension", json!({"entities": ["origin", inner], "type": "horizontal", "value": 25})).unwrap();
    assert_eq!(constraints(&h), free + 1);
    h.app.session.selection = vec![Sel::SketchCurve { id: spline.clone(), sketch: None }];
    h.app.start("sketch.spline.rebuild");
    h.frames_after_preview(4);
    assert!(h.widget("Constraints and dimensions removed with the old points: 1").is_some(), "the window says what goes");

    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert_eq!(constraints(&h), free);
    let (said, _, error) = h.app.status.clone().expect("a status");
    assert!(said.ends_with(". Constraints and dimensions removed: 1.") && !error, "{said}");
    assert!(h.app.offers_undo(), "the message offers Undo");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!((constraints(&h), control_points(&h, &spline)), (free + 1, None), "Undo brings both back");
}

/// #34065: Undo can change the spline behind the window while the window's values stay. What the
/// window said of the old spline is gone at once, before the next preview is in.
#[test]
fn rebuild_spline_drops_its_notes_when_undo_changes_the_spline() {
    let (mut h, _, spline) = line_and_spline("mm", traced_wave());
    let constraints = |h: &Harness| {
        let state = crate::open_meshing::session_world(&h.app.session);
        state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.constraints.len()
    };
    let inner = {
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        match &sk.curves[sk.curve_index(&spline).unwrap()].kind {
            solidcraft_engine::sketch::CurveKind::Spline { pts, .. } => sk.points[pts[100]].id.clone(),
            other => panic!("not a spline: {other:?}"),
        }
    };
    let free = constraints(&h);
    h.app.run("sketch.dimension", json!({"entities": ["origin", inner], "type": "horizontal", "value": 25})).unwrap();
    h.app.session.selection = vec![Sel::SketchCurve { id: spline, sketch: None }];
    h.app.start("sketch.spline.rebuild");
    h.frames_after_preview(4);
    let notes = |h: &Harness| {
        let d = h.app.dialog.as_ref().expect("the window stays open");
        (crate::sketch_modify_ui::rebuild_note(&h.app, d), crate::sketch_modify_ui::rebuild_loss(&h.app, d))
    };
    assert!(matches!(notes(&h), (Some(_), Some(_))), "{:?}", notes(&h));
    let old = h.app.preview.report.clone().expect("the preview's reply");

    h.step(&json!({"click": {"handle": "appbar:undo"}})).unwrap();
    assert_eq!(constraints(&h), free, "Undo took the dimension back");
    assert_eq!(notes(&h).1, None, "no dimension is left to remove");
    h.frames_after_preview(4);
    let new = h.app.preview.report.clone().expect("the next preview's reply");
    assert!(matches!(notes(&h), (Some(_), None)), "{:?}", notes(&h));
    // The old reply, as it stands until the next preview is in, however fast that one was here.
    assert_eq!(old[crate::preview::ASKED], new[crate::preview::ASKED], "the window's values are the same");
    h.app.preview.report = Some(old);
    assert_eq!(notes(&h), (None, None), "not the notes for this spline");
}

/// #34065: in a low window, with Advanced open, the form is longer than its room. How far the curve
/// moves is held between the form and the buttons, so it shows without scrolling.
#[test]
fn rebuild_spline_keeps_the_distance_in_view_in_a_small_window() {
    let (mut h, _, spline) = line_and_spline("mm", traced_wave());
    h.call("ui.resize", json!({"width": 960, "height": 600}));
    h.app.session.selection = vec![Sel::SketchCurve { id: spline, sketch: None }];
    h.app.start("sketch.spline.rebuild");
    h.frames_after_preview(4);
    crate::test_support::click(&mut h, "dialog:section:Advanced");
    h.frames(30);
    let rect = |name: &str| crate::scenario::rect_of(name).unwrap_or_else(|| panic!("{name} is drawn"));
    let (body, notice, ok) = (rect("dialog:body:viewport"), rect("dialog:notice"), rect("dialog:ok"));
    let content = crate::scenario::count_of("dialog:body:content_height").expect("the form's height");
    assert!(content > f64::from(body.height()), "the form is longer than its room: {content} in {body:?}");
    assert!(body.bottom() <= notice.top() + 0.5 && notice.bottom() <= ok.top() + 0.5, "{notice:?} between {body:?} and {ok:?}");
    let note = crate::sketch_modify_ui::rebuild_note(&h.app, h.app.dialog.as_ref().unwrap()).expect("the distance");
    let [x, y] = h.widget(&note).expect("the window says the distance");
    assert!(notice.contains(egui::pos2(x as f32, y as f32)), "{note} at {x}, {y} in {notice:?}");
}

/// #34065: the empty Points box says what leaving it empty means: as few as the tolerance allows,
/// or, with no tolerance, that a number is needed.
#[test]
fn rebuild_spline_points_box_asks_for_a_number_without_a_tolerance() {
    fn texts(shape: &egui::Shape, found: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => found.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, found)),
            _ => {}
        }
    }
    let (mut h, _, spline) = line_and_spline("mm", json!([[0, 0], [20, 10], [40, 0]]));
    h.app.session.selection = vec![Sel::SketchCurve { id: spline, sketch: None }];
    h.app.start("sketch.spline.rebuild");
    let shown = |h: &mut Harness| {
        h.frames_after_preview(4);
        let mut found = Vec::new();
        h.shapes.iter().for_each(|clipped| texts(&clipped.shape, &mut found));
        ["fewest", "type a number"].map(|hint| found.iter().any(|text| text == hint))
    };
    assert_eq!(shown(&mut h), [true, false], "0.01 mm and no number");
    crate::test_support::click(&mut h, "dialog:Tolerance");
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"key": "Backspace"})).unwrap();
    assert_eq!(shown(&mut h), [false, true], "no tolerance");
}

/// #34065: a circular pattern about an inner fit point is released when that point goes. The
/// window says so before OK, the status line says it after, and Undo brings the pattern back.
#[test]
fn rebuild_spline_says_when_a_pattern_is_released() {
    let (mut h, _, spline) = line_and_spline("mm", traced_wave());
    let patterns = |h: &Harness| {
        let state = crate::open_meshing::session_world(&h.app.session);
        state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.patterns.len()
    };
    let inner = {
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        match &sk.curves[sk.curve_index(&spline).unwrap()].kind {
            solidcraft_engine::sketch::CurveKind::Spline { pts, .. } => sk.points[pts[100]].id.clone(),
            other => panic!("not a spline: {other:?}"),
        }
    };
    let seed = h.app.run("sketch.circle.center", json!({"center": [25, -30], "radius": 1})).unwrap()["curves"][0].clone();
    h.app.run("sketch.pattern.circular", json!({"entities": [seed], "center": inner, "count": 3})).unwrap();
    assert_eq!(patterns(&h), 1);
    h.app.session.selection = vec![Sel::SketchCurve { id: spline, sketch: None }];
    h.app.start("sketch.spline.rebuild");
    h.frames_after_preview(4);
    let released = "Circular patterns released, their copies stay as ordinary geometry: 1";
    assert!(h.widget(released).is_some(), "the window says the pattern is released");

    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert_eq!(patterns(&h), 0);
    let (said, _, error) = h.app.status.clone().expect("a status");
    assert!(said.ends_with(&format!(". {released}")) && !error, "{said}");
    assert!(h.app.offers_undo(), "the message offers Undo");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(patterns(&h), 1, "Undo brings the pattern back");
}

/// #34065: the window says how many control points the new spline has and how far the curve
/// moves at most, before anything is changed; the status line says the same once it is done. The
/// spline keeps its id, and one Undo brings the old one back.
#[test]
fn rebuild_spline_says_how_far_the_curve_moves_and_replaces_it_in_place() {
    let (mut h, _, spline) = line_and_spline("mm", traced_wave());
    h.app.session.selection = vec![Sel::SketchCurve { id: spline.clone(), sketch: None }];
    let before = h.app.session.doc.to_json();
    h.app.start("sketch.spline.rebuild");
    h.frames_after_preview(4);
    let bound = h.app.preview.report.as_ref().expect("the preview's reply")["bound"].as_f64().unwrap();
    assert!(bound > 0.0 && bound <= 0.01, "{bound}");
    let distance = crate::length_input::shown_at_most(&h.app.session.doc, bound);
    let note = format!("27 control points; the curve moves by at most {distance}");
    assert!(h.widget(&note).is_some(), "the window says: {note}");
    assert_eq!(crate::sketch_modify_ui::rebuild_loss(&h.app, h.app.dialog.as_ref().unwrap()), None, "nothing else goes");
    assert_eq!(crate::sketch_modify_ui::rebuild_released(&h.app, h.app.dialog.as_ref().unwrap()), None, "no pattern is about its points");
    assert_eq!(h.app.session.doc.to_json(), before, "the preview changes nothing");
    assert_eq!(control_points(&h, &spline), None);

    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_eq!(control_points(&h, &spline), Some((27, 3)), "the same spline, now with control points");
    let (said, _, error) = h.app.status.clone().expect("a status");
    assert_eq!((said.as_str(), error), (format!("Rebuild Spline: 27 control points, the curve moved by at most {distance}").as_str(), false));
    assert!(!h.app.offers_undo(), "nothing went with the old points");

    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(control_points(&h, &spline), None, "one Undo brings the old spline back");
}

/// #34065: values that do not fit the spline are something to change in the window, not a failure
/// to report: the reason is shown without Create Issue, no distance is, and OK changes nothing.
#[test]
fn rebuild_spline_shows_values_that_do_not_fit_as_guidance() {
    let (mut h, _, spline) = line_and_spline("mm", traced_wave());
    h.app.session.selection = vec![Sel::SketchCurve { id: spline.clone(), sketch: None }];
    h.app.start("sketch.spline.rebuild");
    let before = h.app.session.doc.to_json();
    for (tolerance, points, degree, says) in [
        ("0.01", "8", 0, "past the tolerance"),
        ("", "4", 5, "a degree 5 spline needs at least 6 control points"),
        ("", "7.5", 0, "Points must be a whole number"),
        ("", "", 0, "Type a tolerance, a number of points, or both"),
    ] {
        fill_rebuild(&mut h, tolerance, points, degree);
        h.frames_after_preview(4);
        let d = h.app.dialog.as_ref().expect("the window stays open");
        let error = d.error.clone().or_else(|| h.app.preview.error.clone()).expect("a reason");
        assert!(error.contains(says), "{error}");
        assert!(crate::scenario::handle_at("dialog:create_issue").is_none(), "{error}");
        assert_eq!(crate::sketch_modify_ui::rebuild_note(&h.app, d), None, "no distance beside a refusal");
        assert_eq!(h.app.session.doc.to_json(), before);
    }
    // Eight points and no tolerance are fine: the curve may then move as far as it must.
    fill_rebuild(&mut h, "", "8", 0);
    h.frames_after_preview(4);
    let report = h.app.preview.report.clone().expect("the preview's reply");
    assert_eq!(report["points"], 8);
    assert!(report["bound"].as_f64().unwrap() > 0.01, "{report}");
}

/// #34065: an inch design starts with a round size close to 0.01 mm, not with 0.01 in (0.254 mm),
/// and says the distance in inches.
#[test]
fn rebuild_spline_starts_as_close_in_an_inch_design() {
    let (mut h, _, spline) = line_and_spline("in", traced_wave());
    h.app.session.selection = vec![Sel::SketchCurve { id: spline, sketch: None }];
    h.app.start("sketch.spline.rebuild");
    let d = h.app.dialog.as_mut().unwrap();
    let fields: Vec<String> = crate::length_input::fields(&h.app.session.doc, &mut d.kind).into_iter().map(|v| v.clone()).collect();
    assert_eq!(fields, ["0.0005 in"]);
    let sent = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!((sent[0].1["tolerance"].as_f64().unwrap() - 0.0127).abs() < 1e-9, "{sent:?}");
    h.frames_after_preview(4);
    let said = crate::sketch_modify_ui::rebuild_note(&h.app, h.app.dialog.as_ref().unwrap()).expect("the distance");
    assert!(said.ends_with(" in"), "{said}");
}

/// Patterns inside a closed sketch group (#38115): selecting a standalone pattern curve offers
/// Make Group alongside Edit Sketch Pattern; grouping via a single copy pulls in the whole
/// pattern, hides its spacing dimensions and pattern badge while closed (until shown), hides Edit
/// Sketch Pattern in favour of Edit Group Contents on context menu and double-click, restores Edit
/// Sketch Pattern while open, and makes its Browser row select the whole group and open Edit Group
/// Contents on double-click.
#[test]
fn grouped_pattern_offers_make_group_hides_pattern_edits_and_glyphs_while_closed() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.app.run("sketch.create", json!({"plane":"XY","name":"PatternGroup"})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[20,18]})).unwrap();
    let rect = curve_ids(&h);
    let pat = h.app.run("sketch.pattern.rectangular", json!({"entities":rect,"count":2,"spacing":25,"count2":2,"spacing2":20})).unwrap();
    let pat_id = pat["pattern"].as_str().unwrap().to_string();
    let copy_curves: Vec<String> = pat["curves"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    let copy_curve = copy_curves[0].clone();
    let pat_dims: Vec<String> = pat["dimensions"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(pat_dims.len(), 2, "2x2 rectangular pattern creates two spacing dimensions");
    let pat_glyph = pat["constraints"][0].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    h.frames(3);

    let text_of = |id: &str| crate::dim_view::text_rects().into_iter().find(|(d, _)| d == id).map(|(_, r)| r.center());
    let glyph_of = |id: &str| crate::sketch_tools::glyph_positions().into_iter().find(|(g, _)| g == id).map(|(_, p)| p);
    let dim_centers: Vec<(String, egui::Pos2)> =
        pat_dims.iter().map(|d| (d.clone(), text_of(d).expect("pattern spacing dimension shows before grouping"))).collect();
    let glyph_pos = glyph_of(&pat_glyph).expect("pattern badge shows before grouping");

    // Selecting a single curve of the standalone pattern offers Make Group alongside Edit Sketch Pattern.
    h.app.session.selection = vec![Sel::SketchCurve { id: copy_curve.clone(), sketch: None }];
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    assert!(menu.iter().any(|i| i.id == "sketch.group.make" && i.enabled), "standalone pattern offers Make Group");
    assert!(menu.iter().any(|i| i.id == "ui.editSketchPattern" && i.enabled), "standalone pattern offers Edit Sketch Pattern");

    // Grouping via a single copy curve pulls the entire pattern into the closed group.
    let made = h.app.run("sketch.group.make", json!({"curves":[&copy_curve]})).unwrap();
    let group = made["group"].as_str().unwrap().to_string();
    let expected_group_curves = {
        let sk = h.app.session.doc.sketch(sid).unwrap();
        let grp = sk.groups.iter().find(|g| g.id == group).expect("closed group exists");
        assert!(!grp.is_open() && !grp.show_held);
        assert!(grp.patterns.iter().any(|gp| gp.pattern == pat_id), "group carries the pattern");
        let mut expected: Vec<String> = rect.iter().chain(&copy_curves).cloned().collect();
        expected.sort();
        let mut actual = grp.curves.clone();
        actual.sort();
        assert_eq!(actual, expected, "making a group from one copy curve pulls in the whole pattern");
        actual
    };
    h.app.session.selection.clear();
    h.settle();

    // While closed (show_held: false), pattern spacing dimensions and the pattern badge are hidden.
    let hidden = |h: &mut Harness| {
        h.frames(3);
        for (dim_id, pos) in &dim_centers {
            assert!(
                text_of(dim_id).is_none() && crate::dim_view::hit(*pos) != Some(dim_id.clone()),
                "pattern spacing dimension {dim_id} is hidden while closed"
            );
        }
        assert!(
            glyph_of(&pat_glyph).is_none() && crate::sketch_tools::glyph_at(glyph_pos) != Some(pat_glyph.clone()),
            "pattern badge is hidden while closed"
        );
    };
    let shown = |h: &mut Harness| {
        h.frames(3);
        for (dim_id, _) in &dim_centers {
            assert!(text_of(dim_id).is_some(), "pattern spacing dimension {dim_id} shows");
        }
        assert!(glyph_of(&pat_glyph).is_some(), "pattern badge shows");
    };
    hidden(&mut h);

    // Toggling show_constraints draws them again; toggling back hides them.
    h.app.run("sketch.group.properties", json!({"group":group,"show_constraints":true})).unwrap();
    shown(&mut h);
    h.app.run("sketch.group.properties", json!({"group":group,"show_constraints":false})).unwrap();
    hidden(&mut h);

    // Context menu on a curve of the grouped pattern offers Edit Group Contents and hides Edit Sketch Pattern.
    h.app.session.selection = vec![Sel::SketchCurve { id: copy_curve.clone(), sketch: None }];
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    assert!(menu.iter().any(|i| i.id == "ui.editContents" && i.enabled), "closed grouped pattern offers Edit Group Contents");
    assert!(!menu.iter().any(|i| i.id == "ui.editSketchPattern"), "closed grouped pattern hides Edit Sketch Pattern");

    // Double-clicking a curve of the grouped pattern opens Edit Group Contents (not Edit Sketch Pattern).
    let click_world = {
        let state = h.app.session.model.state();
        let ss = state.sketch(sid).unwrap();
        let ci = ss.sketch.curve_index(&copy_curve).unwrap();
        let p = ss.sketch.curves[ci].kind.point_ids()[0];
        let w = ss.plane.to_world(ss.sketch.point(p).unwrap());
        [w.x, w.y, w.z]
    };
    let is_open = |h: &Harness| h.app.session.doc.sketch(sid).unwrap().groups.iter().find(|g| g.id == group).is_some_and(|g| g.is_open());
    h.app.session.selection.clear();
    h.frames(30);
    h.step(&json!({"click":{"world":click_world},"double":true})).unwrap();
    assert!(is_open(&h), "double-click on closed grouped pattern opens Edit Group Contents: {:?}", h.app.status);
    assert!(h.app.dialog.is_none(), "double-click on closed grouped pattern does not open Edit Sketch Pattern");

    // While open (Edit Group Contents), selecting a curve of the pattern restores Edit Sketch Pattern.
    h.app.session.selection = vec![Sel::SketchCurve { id: copy_curve, sketch: None }];
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    assert!(menu.iter().any(|i| i.id == "ui.editSketchPattern" && i.enabled), "open group restores Edit Sketch Pattern");

    // Close the group again: clicking the pattern's Browser row selects the whole group, and
    // double-clicking it opens Edit Group Contents.
    h.app.run("sketch.group.close", json!({})).unwrap();
    assert!(!is_open(&h));
    h.app.session.selection.clear();
    h.frames(6);
    let pat_handle = format!("browser:sketch-pattern:{sid}:{pat_id}");
    assert!(crate::scenario::handle_at(&pat_handle).is_some(), "pattern row is published in the Browser");
    h.step(&json!({"click":{"handle":pat_handle}})).unwrap();
    h.frames(3);
    let mut selected_curves: Vec<String> = h
        .app
        .session
        .selection
        .iter()
        .filter_map(|s| match s {
            Sel::SketchCurve { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    selected_curves.sort();
    assert_eq!(selected_curves, expected_group_curves, "clicking grouped pattern's Browser row selects the whole group");
    h.frames(40);
    h.step(&json!({"click":{"handle":pat_handle},"double":true})).unwrap();
    h.frames(3);
    assert!(is_open(&h), "double-clicking grouped pattern's Browser row opens Edit Group Contents: {:?}", h.app.status);
    assert!(h.app.dialog.is_none(), "double-clicking grouped pattern's Browser row does not open Edit Sketch Pattern");
    h.app.run("sketch.group.close", json!({})).unwrap();
}

/// Patterning a closed sketch group (#38115): clicking a single curve of a closed group while the
/// Rectangular Pattern dialog awaits Entities expands to all curves of the group, submitting makes
/// copy groups driven by the seed group, and both the Browser group menu and viewport selection
/// menu keep Group Properties and Edit Group Contents enabled on the seed group while disabling
/// them on every copy group (leaving Ungroup and Edit Sketch Pattern enabled on both).
#[test]
fn patterned_group_expands_in_pattern_dialog_and_disables_copy_group_edits() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY","name":"PatternedGroups"})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[22,20]})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[16,15],"radius":2.5})).unwrap();
    let mut lug_curves = curve_ids(&h);
    lug_curves.sort();
    assert_eq!(lug_curves.len(), 5, "Lug has a rectangle and a circle");
    let made = h.app.run("sketch.group.make", json!({"curves":&lug_curves,"name":"Lug"})).unwrap();
    let seed_group = made["group"].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    h.frames(3);

    // Start Rectangular Pattern and click ONE curve of the closed group: Entities expands to all curves of Lug.
    h.app.session.selection.clear();
    h.step(&json!({"start":"sketch.pattern.rectangular"})).unwrap();
    assert!(h.app.dialog.as_ref().expect("Rectangular Pattern dialog").inputs[0].items.is_empty());
    h.step(&json!({"click":{"sketch":[13,10]}})).unwrap();
    let d = h.app.dialog.clone().expect("Rectangular Pattern dialog stays open");
    let mut picked: Vec<String> = d.inputs[0]
        .items
        .iter()
        .filter_map(|s| match s {
            Sel::SketchCurve { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    picked.sort();
    assert_eq!(picked, lug_curves, "clicking one curve of closed group Lug expands Entities to all its curves");
    assert_eq!(d.inputs[0].items.len(), lug_curves.len(), "no extraneous picks: {:?}", d.inputs[0].items);

    // Submit the dialog (default Count 3) to create 1 seed group + 2 copy groups.
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds[0].0, "sketch.pattern.rectangular");
    let out = h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
    h.app.dialog = None;
    h.settle();

    let pat_id = out["pattern"].as_str().unwrap().to_string();
    let copy_groups: Vec<String> = out["groups"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(copy_groups.len(), 2, "3-instance rectangular pattern of Lug creates 2 copy groups: {out}");
    let (seed_curve, copy_curves): (String, Vec<(String, String)>) = {
        let sk = h.app.session.doc.sketch(sid).unwrap();
        assert_eq!(sk.groups.len(), 3, "1 seed group + 2 copy groups");
        let seed_c = sk.groups.iter().find(|g| g.id == seed_group).unwrap().curves[0].clone();
        let copy_cs = copy_groups.iter().map(|cg| (cg.clone(), sk.groups.iter().find(|g| g.id == *cg).unwrap().curves[0].clone())).collect();
        (seed_c, copy_cs)
    };

    let has = |menu: &[crate::ui_kit::Item], id: &str, enabled: bool| menu.iter().any(|i| i.id == id && i.enabled == enabled);

    // Seed group: Target::SketchGroup and viewport curve selection offer Group Properties,
    // Edit Group Contents, Ungroup, and Edit Sketch Pattern, all enabled.
    h.app.session.selection = vec![Sel::SketchCurve { id: seed_curve, sketch: None }];
    let seed_target = crate::context_menu::Target::SketchGroup { sketch: sid, group: seed_group };
    for (where_, menu) in [
        ("seed Target::SketchGroup", crate::context_menu::items(&h.app, &seed_target)),
        ("seed Viewport", crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport)),
    ] {
        assert!(has(&menu, "ui.groupProperties", true), "{where_} enables Group Properties: {menu:?}");
        assert!(has(&menu, "ui.editContents", true), "{where_} enables Edit Group Contents: {menu:?}");
        assert!(has(&menu, "sketch.group.ungroup", true), "{where_} enables Ungroup: {menu:?}");
        assert!(
            menu.iter().any(|i| i.id == "ui.editSketchPattern" && i.enabled && i.params == Some(json!({"pattern":pat_id}))),
            "{where_} enables Edit Sketch Pattern: {menu:?}"
        );
    }

    // Copy groups: Group Properties and Edit Group Contents are disabled, while Ungroup and
    // Edit Sketch Pattern stay enabled in both Target::SketchGroup and viewport selection menus.
    for (copy_group, copy_curve) in copy_curves {
        h.app.session.selection = vec![Sel::SketchCurve { id: copy_curve, sketch: None }];
        let copy_target = crate::context_menu::Target::SketchGroup { sketch: sid, group: copy_group };
        for (where_, menu) in [
            ("copy Target::SketchGroup", crate::context_menu::items(&h.app, &copy_target)),
            ("copy Viewport", crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport)),
        ] {
            assert!(has(&menu, "ui.groupProperties", false), "{where_} disables Group Properties: {menu:?}");
            assert!(has(&menu, "ui.editContents", false), "{where_} disables Edit Group Contents: {menu:?}");
            assert!(has(&menu, "sketch.group.ungroup", true), "{where_} enables Ungroup: {menu:?}");
            assert!(
                menu.iter().any(|i| i.id == "ui.editSketchPattern" && i.enabled && i.params == Some(json!({"pattern":pat_id}))),
                "{where_} enables Edit Sketch Pattern: {menu:?}"
            );
        }
    }
}

/// Group Properties on a group carrying a sketch pattern must honor removing one member of that
/// pattern (rather than re-expanding the remaining pattern member and dropping the removal), while
/// still expanding a newly added member of an external pattern to the whole external pattern.
#[test]
fn group_properties_preserves_carried_pattern_removals_while_expanding_added_patterns() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY","name":"GroupPropsPatternRemoval"})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[10,0]],"ids":["p1"]})).unwrap();
    let pat1 = h.app.run("sketch.pattern.rectangular", json!({"entities":["p1"],"count":2,"spacing":20})).unwrap();
    let p1_copy = pat1["curves"][0].as_str().unwrap().to_string();
    h.app.run("sketch.line", json!({"points":[[0,20],[10,20]],"ids":["plain"]})).unwrap();
    // Second external pattern (not in the group yet).
    h.app.run("sketch.line", json!({"points":[[0,40],[10,40]],"ids":["q1"]})).unwrap();
    let pat2 = h.app.run("sketch.pattern.rectangular", json!({"entities":["q1"],"count":2,"spacing":20})).unwrap();
    let q1_copy = pat2["curves"][0].as_str().unwrap().to_string();

    let made = h.app.run("sketch.group.make", json!({"curves":["p1",&p1_copy,"plain"],"name":"Carrier"})).unwrap();
    let group = made["group"].as_str().unwrap().to_string();
    h.app.session.selection = vec![Sel::SketchCurve { id: "plain".into(), sketch: None }];
    h.settle();

    // Open Group Properties for Carrier.
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let edit = menu.iter().find(|item| item.id == "ui.groupProperties").unwrap();
    crate::context_menu::run_item(&mut h.app, edit, egui::pos2(0.0, 0.0));
    let d = h.app.dialog.as_mut().expect("Group Properties dialog opened");
    // Remove `p1_copy` (keeping `p1` and `plain`) AND add only `q1_copy` from the external pattern.
    d.inputs[0].items.retain(|sel| !matches!(sel, Sel::SketchCurve { id, .. } if id == &p1_copy));
    d.inputs[0].items.push(Sel::SketchCurve { id: q1_copy.clone(), sketch: None });
    let d = h.app.dialog.clone().unwrap();
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds[0].0, "sketch.group.properties");
    let remove: Vec<&str> = cmds[0].1["remove"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    let mut add: Vec<&str> = cmds[0].1["add"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    add.sort();
    let mut want_add = vec!["q1", q1_copy.as_str()];
    want_add.sort();
    assert_eq!(remove, vec![p1_copy.as_str()], "removed carried-pattern member must stay in `remove`");
    assert_eq!(add, want_add, "newly added external pattern member must expand to whole pattern");

    h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
    let sk = h.app.session.doc.sketch(sid).unwrap();
    let b = sk.groups.iter().find(|b| b.id == group).unwrap();
    assert!(!b.curves.iter().any(|c| c == &p1_copy), "removed pattern copy left the group: {:?}", b.curves);
    assert!(b.curves.iter().any(|c| c == "q1") && b.curves.iter().any(|c| c == &q1_copy), "external pattern joined whole: {:?}", b.curves);
    assert_eq!(b.patterns.len(), 1, "only the newly added external pattern is carried now: {:?}", b.patterns);
    assert_eq!(b.patterns[0].pattern, pat2["pattern"].as_str().unwrap());
}
