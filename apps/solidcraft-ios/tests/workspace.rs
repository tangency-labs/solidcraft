//! Runs the shared UI against the iPad host's dependencies without compiling
//! the UI crate's full unit-test module or needing a GPU/window.

use serde_json::{Value, json};
use solidcraft_ui_egui::scenario::{Harness, rect_of};

#[cfg(target_os = "ios")]
#[test]
fn native_bundled_fonts_keep_interface_scripts_after_preference_changes() {
    let ctx = egui::Context::default();
    for ((language, sample), selected_font) in [
        ("ar", "إعدادات العرض"),
        ("de", "Größe ändern"),
        ("en", "Settings tools"),
        ("he", "הגדרות תצוגה"),
        ("ja", "日本語テスト"),
        ("ko", "설정 도구 모형"),
        ("vi", "Thiết lập chế độ"),
        ("zh", "设置专属工具缩略图"),
    ]
    .into_iter()
    .flat_map(|sample| ["", solidcraft_engine::sketch::DEFAULT_FONT_FAMILY].into_iter().map(move |selected| (sample, selected)))
    {
        for wait in [true, false] {
            if wait {
                solidcraft_ui_egui::fonts::setup_fonts_for(&ctx, language, selected_font);
            } else {
                solidcraft_ui_egui::fonts::setup_fonts_without_waiting(&ctx, language, selected_font);
            }
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
            if !selected_font.is_empty() {
                assert_eq!(
                    ctx.fonts(|f| f.definitions().families[&egui::FontFamily::Proportional][0].clone()),
                    solidcraft_ui_egui::ui_kit::type_face::UI_FONT,
                );
            }
            for font in [egui::FontId::proportional(14.0), solidcraft_ui_egui::ui_kit::type_face::semibold(14.0), egui::FontId::monospace(14.0)] {
                assert!(ctx.fonts_mut(|f| f.has_glyphs(&font, sample)), "{language}: {font:?}");
            }
        }
    }
}

fn tablet_box() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    h.app.preferences.tablet_layout = true;
    h.app.preferences.pencil_mode = true;
    h.app.preferences.touchscreen_navigation = true;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[0,0,0]})).unwrap();
    h.app.animate_fit_all();
    h.frames(40);
    h
}

fn screen(h: &mut Harness, world: [f64; 3]) -> egui::Pos2 {
    let [x, y] = h.at(&json!({"world":world})).unwrap();
    egui::pos2(x as f32, y as f32)
}

fn native_mouse_mirror(events: &mut Vec<egui::Event>, phase: egui::TouchPhase, pos: egui::Pos2) {
    // Match egui-winit: only the first touch owns this mirror; cancellation has no release.
    if matches!(phase, egui::TouchPhase::Start | egui::TouchPhase::Move) {
        events.push(egui::Event::PointerMoved(pos));
    }
    if matches!(phase, egui::TouchPhase::Start | egui::TouchPhase::End) {
        events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: phase == egui::TouchPhase::Start,
            modifiers: egui::Modifiers::NONE,
        });
    }
    if matches!(phase, egui::TouchPhase::End | egui::TouchPhase::Cancel) {
        events.push(egui::Event::PointerGone);
    }
}

fn touch_frame(h: &mut Harness, id: u64, phase: egui::TouchPhase, pos: egui::Pos2, mirror: bool) {
    use solidcraft_ui_egui::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    let native_phase = match phase {
        egui::TouchPhase::Start => Phase::Down,
        egui::TouchPhase::Move => Phase::Move,
        egui::TouchPhase::End => Phase::Up,
        egui::TouchPhase::Cancel => Phase::Cancel,
    };
    let mut input = PointerFrame { native_touch_pointer: true, ..Default::default() };
    input.push(PointerEvent::new(Source::Touch, id as i64, native_phase, pos, 0.0));
    input.note_touch_source(egui::TouchId(id), Source::Touch);
    let mut events = vec![egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos, force: None }];
    if mirror {
        native_mouse_mirror(&mut events, phase, pos);
    }
    h.frame_with_input(events, input);
}

fn finger_tap(h: &mut Harness, pos: egui::Pos2, id: u64) {
    touch_frame(h, id, egui::TouchPhase::Start, pos, true);
    touch_frame(h, id, egui::TouchPhase::End, pos, true);
    h.frames(3);
}

fn document_menu_pick(h: &mut Harness, id: &str) {
    h.run(&json!([{"click":{"handle":"tablet:header:documents"}}])).unwrap();
    if rect_of(id).is_some() {
        h.run(&json!([{"click":{"handle":id}}])).unwrap();
        return;
    }
    let scroll_at =
        ["tablet:view.browser", "tablet:view.timeline", "tablet:document:0", "tablet:view:new", "tablet:view:close", "tablet:document:close"]
            .into_iter()
            .find_map(rect_of)
            .unwrap()
            .center();
    h.call("ui.scroll", json!({"x":scroll_at.x,"y":scroll_at.y,"delta":1000}));
    h.frames(15);
    for _ in 0..6 {
        if rect_of(id).is_some() {
            h.run(&json!([{"click":{"handle":id}}])).unwrap();
            return;
        }
        h.call("ui.scroll", json!({"x":scroll_at.x,"y":scroll_at.y,"delta":-160}));
        h.frames(15);
    }
    panic!("document menu item {id} is not reachable by scrolling");
}

fn pencil_frame(h: &mut Harness, phase: egui::TouchPhase, pos: egui::Pos2, mirror: bool) {
    pencil_events(h, &[(phase, pos)], mirror);
}

fn pencil_events(h: &mut Harness, contacts: &[(egui::TouchPhase, egui::Pos2)], mirror: bool) {
    use solidcraft_ui_egui::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    let mut input = PointerFrame { native_touch_pointer: true, ..Default::default() };
    let mut events = Vec::new();
    for &(phase, pos) in contacts {
        let native_phase = match phase {
            egui::TouchPhase::Start => Phase::Down,
            egui::TouchPhase::Move => Phase::Move,
            egui::TouchPhase::End => Phase::Up,
            egui::TouchPhase::Cancel => Phase::Cancel,
        };
        let mut pen = PointerEvent::new(Source::Pen, 99, native_phase, pos, 0.0);
        pen.buttons = u16::from(matches!(phase, egui::TouchPhase::Start | egui::TouchPhase::Move));
        pen.button = Some(0);
        pen.sample.pressure = Some(0.5);
        input.push(pen);
        events.push(egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(99), phase, pos, force: Some(0.5) });
        if mirror {
            native_mouse_mirror(&mut events, phase, pos);
        }
    }
    input.note_touch_source(egui::TouchId(99), Source::Pen);
    h.frame_with_input(events, input);
}

#[test]
fn native_pencil_draws_with_a_finger_already_resting_on_the_canvas() {
    for (finger_first, cancel_palm) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = false;
        h.app.ui.show_timeline = false;
        h.app.preferences.tablet_layout = true;
        h.app.preferences.pencil_mode = true;
        h.app.preferences.touchscreen_navigation = true;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.frames(40);
        h.run(&json!([{"click":{"handle":"toolbar:sketch.line"}}])).unwrap();
        let point = |h: &mut Harness, x| {
            let [sx, sy] = h.at(&json!({"sketch":[x,0.0]})).unwrap();
            egui::pos2(sx as f32, sy as f32)
        };
        let a = point(&mut h, 0.0);
        let b = point(&mut h, 10.0);
        let palm = a + egui::vec2(80.0, 100.0);
        let camera = h.app.cam;
        if finger_first {
            touch_frame(&mut h, 1, egui::TouchPhase::Start, palm, true);
        }
        pencil_frame(&mut h, egui::TouchPhase::Start, a, !finger_first);
        if !finger_first {
            touch_frame(&mut h, 1, egui::TouchPhase::Start, palm, false);
        }
        assert!(h.ctx.input(|input| input.pointer.primary_down()), "the later Pencil owns the widget pointer");
        assert_eq!(h.ctx.input(|input| input.pointer.latest_pos()), Some(a));
        touch_frame(&mut h, 1, egui::TouchPhase::Move, palm + egui::vec2(30.0, 0.0), finger_first);
        if cancel_palm {
            touch_frame(&mut h, 1, egui::TouchPhase::Cancel, palm, finger_first);
            assert!(h.ctx.input(|input| input.pointer.primary_down()), "cancelling the palm must not cancel the Pencil");
        }
        pencil_frame(&mut h, egui::TouchPhase::End, a, !finger_first || cancel_palm);
        pencil_frame(&mut h, egui::TouchPhase::Start, b, !finger_first || cancel_palm);
        pencil_frame(&mut h, egui::TouchPhase::End, b, !finger_first || cancel_palm);
        if !cancel_palm {
            touch_frame(&mut h, 1, egui::TouchPhase::End, palm, true);
        }
        h.frames(3);
        assert_eq!(h.app.cam, camera, "the resting finger never moves the canvas during a Pencil stroke");
        h.run(&json!([{"expect":{"sketch_curves":{"own":1},"errors":0}}])).unwrap();
        assert!(!h.ctx.input(|input| input.pointer.primary_down()));
        pencil_frame(&mut h, egui::TouchPhase::Start, b + egui::vec2(40.0, 0.0), true);
        pencil_frame(&mut h, egui::TouchPhase::Cancel, b + egui::vec2(40.0, 0.0), true);
        h.frames(3);
        assert!(!h.ctx.input(|input| input.pointer.primary_down()));
        h.run(&json!([{"expect":{"sketch_curves":{"own":1},"errors":0}}])).unwrap();
        h.run(&json!([
            {"click":{"handle":"tablet:input_mode"}},
            {"expect":{"prefs":{"pencil_mode":false}}}
        ]))
        .unwrap();
        let c = point(&mut h, 20.0);
        finger_tap(&mut h, c, 2);
        h.run(&json!([{"expect":{"sketch_curves":{"own":2},"errors":0}}])).unwrap();
    }
}

#[test]
fn native_pencil_loss_cancels_the_press_and_allows_the_next_stroke() {
    use solidcraft_ui_egui::input_sources::PointerFrame;
    let mut h = tablet_box();
    let at = screen(&mut h, [10.0, 5.0, 10.0]);
    pencil_frame(&mut h, egui::TouchPhase::Start, at, true);
    assert!(h.ctx.input(|input| input.pointer.primary_down()));
    h.frame_with_input(Vec::new(), PointerFrame { lost: true, native_touch_pointer: true, ..Default::default() });
    h.frames(3);
    assert!(!h.ctx.input(|input| input.pointer.primary_down()));
    assert!(!h.app.session.has_selection(), "losing a held Pencil must not turn it into a click");
    pencil_frame(&mut h, egui::TouchPhase::Start, at, true);
    pencil_frame(&mut h, egui::TouchPhase::End, at, true);
    h.frames(3);
    assert!(matches!(h.app.session.selection.as_slice(), [solidcraft_engine::Sel::Edge { .. }]), "the next Pencil contact works normally");
}

#[test]
fn native_pencil_cancellation_preserves_a_fresh_press_in_the_same_frame() {
    let mut h = tablet_box();
    let old = screen(&mut h, [10.0, 5.0, 10.0]);
    let fresh = screen(&mut h, [5.0, 0.0, 10.0]);
    pencil_frame(&mut h, egui::TouchPhase::Start, old, true);
    pencil_events(&mut h, &[(egui::TouchPhase::Cancel, old), (egui::TouchPhase::Start, fresh)], true);
    assert!(h.ctx.input(|input| input.pointer.primary_down()), "the new contact owns a fresh widget press");
    assert_eq!(h.ctx.input(|input| input.pointer.press_origin()), Some(fresh));
    assert!(!h.app.session.has_selection(), "cancellation does not click the old contact");
    pencil_frame(&mut h, egui::TouchPhase::End, fresh, true);
    h.frames(3);
    assert!(matches!(h.app.session.selection.as_slice(), [solidcraft_engine::Sel::Edge { .. }]), "the new contact can click");
}

#[test]
fn cancelled_native_brush_strokes_never_commit_on_a_later_release() {
    use solidcraft_ui_egui::input_sources::PointerFrame;
    for lost in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = false;
        h.app.ui.show_timeline = false;
        h.app.preferences.tablet_layout = true;
        h.app.preferences.pencil_mode = true;
        let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.frames(40);
        h.app.start("sketch.brush_3d");
        h.frames(3);
        h.run(&json!([{"expect":{"tool":"sketch.brush_3d"}}])).unwrap();
        let strokes = |h: &Harness| h.app.session.doc.sketch(sketch).unwrap().wires.len();
        let a = screen(&mut h, [0.0, 0.0, 0.0]);
        let b = a + egui::vec2(80.0, 0.0);
        // Ink is stored as wires, not the two-dimensional curves counted by sketch_curves.
        // First prove that these native input events really start and commit a brush stroke.
        pencil_frame(&mut h, egui::TouchPhase::Start, a, true);
        pencil_frame(&mut h, egui::TouchPhase::Move, b, true);
        pencil_frame(&mut h, egui::TouchPhase::End, b, true);
        h.frames(3);
        assert_eq!(strokes(&h), 1, "the positive control commits a native Pencil stroke");
        let a = a + egui::vec2(0.0, 40.0);
        let b = b + egui::vec2(0.0, 40.0);
        pencil_frame(&mut h, egui::TouchPhase::Start, a, true);
        pencil_frame(&mut h, egui::TouchPhase::Move, b, true);
        h.frame();
        let preview = |h: &Harness| {
            h.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Path(path)
                if path.points.first() == Some(&a) && path.points.last() == Some(&b))
            })
        };
        assert!(preview(&h), "the interrupted contact has a visible pending brush stroke");
        assert_eq!(strokes(&h), 1, "the preview is not committed yet");
        if lost {
            h.frame_with_input(Vec::new(), PointerFrame { lost: true, native_touch_pointer: true, ..Default::default() });
        } else {
            pencil_frame(&mut h, egui::TouchPhase::Cancel, b, true);
        }
        assert!(!preview(&h), "cancellation removes the pending stroke immediately");
        h.frame_with(vec![egui::Event::PointerButton {
            pos: b,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert_eq!(strokes(&h), 1, "an unrelated release cannot commit the cancelled stroke");
        pencil_frame(&mut h, egui::TouchPhase::Start, a, true);
        pencil_frame(&mut h, egui::TouchPhase::Move, b, true);
        pencil_frame(&mut h, egui::TouchPhase::End, b, true);
        h.frames(3);
        assert_eq!(strokes(&h), 2, "a fresh native contact still commits after cancellation");
        h.run(&json!([{"expect":{"errors":0}}])).unwrap();
    }
}

#[test]
fn native_finger_cancellation_releases_the_pointer_without_selecting() {
    let mut h = tablet_box();
    h.app.preferences.pencil_mode = false;
    h.frames(3);
    let at = screen(&mut h, [10.0, 5.0, 10.0]);
    touch_frame(&mut h, 1, egui::TouchPhase::Start, at, true);
    assert!(h.ctx.input(|input| input.pointer.primary_down()));
    touch_frame(&mut h, 1, egui::TouchPhase::Cancel, at, true);
    h.frames(3);
    assert!(!h.ctx.input(|input| input.pointer.primary_down()));
    assert!(!h.app.session.has_selection(), "native cancellation has no click");
    finger_tap(&mut h, at, 2);
    assert!(matches!(h.app.session.selection.as_slice(), [solidcraft_engine::Sel::Edge { .. }]), "the next finger tap works normally");
}

#[test]
fn tablet_finger_tap_selects_an_edge_with_forgiving_reach() {
    let mut h = tablet_box();
    let a = screen(&mut h, [10.0, 0.0, 10.0]);
    let b = screen(&mut h, [10.0, 10.0, 10.0]);
    let middle = a + (b - a) * 0.5;
    let face = screen(&mut h, [5.0, 5.0, 10.0]);
    let tangent = (b - a).normalized();
    let mut outward = egui::vec2(-tangent.y, tangent.x);
    if outward.dot(face - middle) > 0.0 {
        outward = -outward;
    }
    let near = middle + outward * 10.0;
    finger_tap(&mut h, near, 1);
    assert!(
        matches!(h.app.session.selection.as_slice(), [solidcraft_engine::Sel::Edge { .. }]),
        "a fingertip 10 points from the edge selects it: {:?}",
        h.app.session.selection
    );
    assert!(h.app.session.active_sketch.is_none());

    let other = screen(&mut h, [5.0, 0.0, 10.0]);
    finger_tap(&mut h, other, 2);
    assert_eq!(h.app.session.selection.len(), 2, "successive fingertip picks build a multi-edge selection");
    assert!(h.app.session.selection.iter().all(|pick| matches!(pick, solidcraft_engine::Sel::Edge { .. })));
    finger_tap(&mut h, near, 3);
    assert_eq!(h.app.session.selection.len(), 1, "tapping an already selected edge removes only that edge");

    h.app.run("select.clear", json!({})).unwrap();
    h.frames(30);
    // The wider reach belongs to touch; a mouse at the same point must not acquire the edge.
    h.run(&json!([{"click":[near.x, near.y]}])).unwrap();
    assert!(!h.app.session.selection.iter().any(|pick| matches!(pick, solidcraft_engine::Sel::Edge { .. })));
}

#[test]
fn tablet_touch_drag_cancel_and_multitouch_do_not_select_edges() {
    for gesture in ["drag", "short_drag", "cancel", "two_fingers"] {
        let mut h = tablet_box();
        let at = screen(&mut h, [10.0, 5.0, 10.0]);
        let before = h.app.cam;
        touch_frame(&mut h, 1, egui::TouchPhase::Start, at, true);
        match gesture {
            "drag" => {
                for step in 1..=4 {
                    touch_frame(&mut h, 1, egui::TouchPhase::Move, at + egui::vec2(step as f32 * 15.0, 0.0), true);
                }
                assert_ne!(h.app.cam, before, "a finger drag continues to navigate");
                // Returning to the landing point still must not turn a drag into a tap.
                touch_frame(&mut h, 1, egui::TouchPhase::Move, at, true);
                touch_frame(&mut h, 1, egui::TouchPhase::End, at, true);
            }
            "two_fingers" => {
                let other = at + egui::vec2(60.0, 0.0);
                touch_frame(&mut h, 2, egui::TouchPhase::Start, other, false);
                let delta = egui::vec2(20.0, 12.0);
                touch_frame(&mut h, 1, egui::TouchPhase::Move, at + delta, true);
                touch_frame(&mut h, 2, egui::TouchPhase::Move, other + delta, false);
                assert_ne!(h.app.cam, before, "two-finger navigation remains available");
                touch_frame(&mut h, 2, egui::TouchPhase::End, other + delta, false);
                touch_frame(&mut h, 1, egui::TouchPhase::End, at + delta, true);
            }
            "short_drag" => {
                touch_frame(&mut h, 1, egui::TouchPhase::Move, at + egui::vec2(8.0, 0.0), true);
                touch_frame(&mut h, 1, egui::TouchPhase::Move, at, true);
                touch_frame(&mut h, 1, egui::TouchPhase::End, at, true);
            }
            _ => touch_frame(&mut h, 1, egui::TouchPhase::Cancel, at, true),
        }
        h.frames(3);
        assert!(!h.app.session.has_selection(), "{gesture} must not select an edge");
        assert!(h.app.session.active_sketch.is_none());
        if gesture == "cancel" {
            assert_eq!(h.app.cam, before);
        }
    }
}

#[test]
fn tablet_finger_picks_joint_glyphs_before_the_geometry_beneath() {
    for pencil_mode in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = false;
        h.app.ui.show_timeline = false;
        h.app.preferences.tablet_layout = true;
        h.app.preferences.pencil_mode = pencil_mode;
        h.app.preferences.touchscreen_navigation = true;
        for (name, x) in [("A", 0), ("B", 30)] {
            h.app.run("component.activate", json!({"component":"root"})).unwrap();
            h.app.run("component.create", json!({"name":name})).unwrap();
            h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[x,0,0]})).unwrap();
        }
        h.app.run("component.activate", json!({"component":"root"})).unwrap();
        h.app.run("occurrence.ground", json!({"occurrence":"A:1","grounded":true})).unwrap();
        h.app
            .run(
                "joint.create",
                json!({
                    "type":"revolute", "name":"Hinge",
                    "a":{"occurrence":"A:1","face":[10,10,10]},
                    "b":{"occurrence":"B:1","face":[40,10,0]}
                }),
            )
            .unwrap();
        h.app.animate_fit_all();
        h.frames(40);
        let joint = h.app.session.doc.assembly.joints[0].id;
        let [x, y] = h.at(&json!({"handle":"joint-glyph:Hinge"})).unwrap();
        let at = egui::pos2(x as f32, y as f32);
        finger_tap(&mut h, at, 1);
        assert_eq!(h.app.tree.picked_joints, [joint]);
        assert!(!h.app.session.has_selection(), "the geometry beneath the glyph is not selected");
        finger_tap(&mut h, at, 2);
        assert!(h.app.tree.picked_joints.is_empty());
        assert!(!h.app.session.has_selection(), "a repeated joint tap toggles it without selecting the body beneath");
    }
}

#[test]
fn tablet_finger_picks_sketch_dimension_labels() {
    for pencil_mode in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = false;
        h.app.ui.show_timeline = false;
        h.app.preferences.tablet_layout = true;
        h.app.preferences.pencil_mode = pencil_mode;
        h.app.preferences.touchscreen_navigation = true;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,0],[20,0]],"infer":false})).unwrap();
        let dimension = h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.call("ui.camera", json!({"target":[10,4,0],"distance":80}));
        h.frames(40);
        let [x, y] = h.at(&json!({"dimension":dimension["param"]})).unwrap();
        finger_tap(&mut h, egui::pos2(x as f32, y as f32), 1);
        assert!(matches!(h.app.session.selection.as_slice(), [solidcraft_engine::Sel::SketchConstraint { .. }]), "the label owns its tap");
    }
}

#[test]
fn tablet_finger_places_circular_pattern_centres_in_empty_sketch_space() {
    for pencil_mode in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = false;
        h.app.ui.show_timeline = false;
        h.app.preferences.tablet_layout = true;
        h.app.preferences.pencil_mode = pencil_mode;
        h.app.preferences.touchscreen_navigation = true;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center":[20,0],"radius":2,"id":"seed"})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.call("ui.camera", json!({"target":[0,0,0],"distance":120}));
        h.frames(40);
        h.app.start("sketch.pattern.circular");
        let dialog = h.app.dialog.as_mut().unwrap();
        dialog.inputs[0].items = vec![solidcraft_engine::Sel::SketchCurve { id: "seed".into(), sketch: None }];
        h.frames(3);
        h.run(&json!([{"click":{"handle":"dialog:Center"}}])).unwrap();
        let at = screen(&mut h, [-10.0, 15.0, 0.0]);
        finger_tap(&mut h, at, 1);
        let centre = &h.app.dialog.as_ref().unwrap().inputs[1].items;
        assert!(matches!(centre.as_slice(), [solidcraft_engine::Sel::Vertex { body, point }]
            if body.is_empty() && (point.x + 10.0).abs() < 0.01 && (point.y - 15.0).abs() < 0.01));
        h.app.dialog = None;
        h.app.start("sketch.move");
        let dialog = h.app.dialog.as_mut().unwrap();
        dialog.inputs[0].items = vec![solidcraft_engine::Sel::SketchCurve { id: "seed".into(), sketch: None }];
        let before = dialog.inputs.clone();
        h.frames(3);
        finger_tap(&mut h, at, 2);
        let after = &h.app.dialog.as_ref().unwrap().inputs;
        assert_eq!(
            after.iter().map(|input| &input.items).collect::<Vec<_>>(),
            before.iter().map(|input| &input.items).collect::<Vec<_>>(),
            "empty space does not add a position to Sketch Move"
        );
    }
}

#[test]
fn tablet_workspace_interactions() {
    let steps: Value = serde_json::from_str(include_str!("../../../crates/ui-egui/tests/scenarios/tablet_workspace.json")).unwrap();
    Harness::new().run(&steps).unwrap();
}

#[test]
fn tablet_preference_round_trip_preserves_desktop_choices() {
    let mut h = Harness::new();
    assert!(!h.app.preferences.tablet_layout, "the shared desktop default remains unchanged");
    h.run(&json!([
        {"call":"ui.home","params":{"open":false}},
        {"call":"ui.prefs","params":{"ribbon_tabs_only":true,"tablet_layout":true}}
    ]))
    .unwrap();
    document_menu_pick(&mut h, "tablet:view.browser");
    // View toggles commit their panel placement on the following host frame.
    h.frames(3);
    let browser_requested =
        |h: &Harness| h.app.panel_runtime().unwrap().layout().layout().instances.iter().find(|panel| panel.id.0 == "browser").unwrap().requested_open;
    assert_eq!(browser_requested(&h), h.app.ui.show_browser, "the visibility toggle reaches the saved panel state");
    let saved = h.app.prefs();
    let before: Value = serde_json::from_str(&saved).unwrap();
    assert!(before["panel_layout"].is_object(), "the test saves an actual panel layout record");
    for tablet in [true, false] {
        let mut stored = before.clone();
        stored["preferences"]["tablet_layout"] = json!(tablet);
        let mut restored = Harness::new();
        // The native host loads preferences before its first frame creates the panel host.
        *restored.app = solidcraft_ui_egui::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        restored.app.load_prefs(&stored.to_string());
        restored.frames(4);
        assert_eq!(restored.app.preferences.tablet_layout, tablet);
        assert!(restored.app.preferences.ribbon_tabs_only);
        assert_eq!(browser_requested(&restored), browser_requested(&h), "the saved browser requested_open state is restored");
        assert_eq!(restored.app.ui.show_browser, h.app.ui.show_browser, "the visibility mirror agrees with the restored layout");
        assert_eq!(restored.app.ui.show_timeline, h.app.ui.show_timeline);
        restored.run(&json!([{ "call":"ui.prefs", "params":{"tablet_layout":false} }])).unwrap();
        let after: Value = serde_json::from_str(&restored.app.prefs()).unwrap();
        assert!(!restored.app.preferences.tablet_layout);
        assert!(restored.app.preferences.ribbon_tabs_only);
        assert_eq!(before["panel_layout"], after["panel_layout"], "switching chrome preserves the saved panel layout");
    }
}

#[test]
fn tablet_ribbon_keeps_solidcraft_controls_touch_sized_inside_each_window() {
    let mut h = Harness::new();
    h.run(&json!([
        {"call":"ui.home","params":{"open":false}},
        {"call":"ui.prefs","params":{"tablet_layout":true,"ribbon_tabs_only":false}}
    ]))
    .unwrap();
    for (width, height) in [(1280, 720), (1024, 768), (768, 1024), (800, 600)] {
        h.run(&json!([{ "call":"ui.resize", "params":{"width":width,"height":height} }])).unwrap();
        assert!(rect_of("tablet:rail").is_none(), "the private tool rail is gone");
        let ribbon = rect_of("toolbar").unwrap();
        assert!(h.ctx.content_rect().contains_rect(ribbon), "ribbon stays inside {width} x {height}");
        for id in ["ribbon:workspace", "tab:MODEL", "button:sketch.create"] {
            let rect = rect_of(id).unwrap_or_else(|| panic!("missing {id} at {width} x {height}"));
            assert!(ribbon.contains_rect(rect), "{id} stays inside the ribbon at {width} x {height}: {rect:?}");
            assert!(rect.width() >= 48.0 && rect.height() >= 48.0, "{id} keeps a 48-point touch target: {rect:?}");
        }
        let layout = &h.app.universal_panel_frame().unwrap().layout;
        let capacity = solidcraft_ui_egui::panel_runtime::egui_rect(layout.capacity);
        assert!(capacity.top() >= ribbon.bottom(), "panels reserve the top ribbon");
        assert!(capacity.left() < 24.0, "no left rail takes panel capacity");
        let header = rect_of("tablet:header").unwrap();
        assert!(h.ctx.content_rect().contains_rect(header));
        let mut header_buttons = Vec::new();
        for id in [
            "tablet:header:home",
            "tablet:header:file",
            "tablet:header:save",
            "tablet:header:undo",
            "tablet:header:redo",
            "tablet:header:documents",
            "tablet:input_mode",
            "tablet:header:settings",
        ] {
            let rect = rect_of(id).unwrap();
            assert!(header.contains_rect(rect), "{id} stays inside the header at {width} x {height}");
            assert!(rect.width() >= 48.0 && rect.height() >= 48.0, "{id} keeps a 48-point touch target: {rect:?}");
            for other in &header_buttons {
                assert!(!rect.intersects(*other), "{id} does not overlap another header action");
            }
            header_buttons.push(rect);
        }
        for id in ["fit", "home", "selection_mode", "visual_style", "display"] {
            let rect = rect_of(&format!("nav:slot:{id}")).unwrap();
            assert!(h.ctx.content_rect().contains_rect(rect), "navigation {id} stays on screen");
            assert!(rect.width() >= 48.0 && rect.height() >= 48.0, "navigation {id} remains touch-sized: {rect:?}");
        }
    }
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    for (width, height) in [(1024, 768), (768, 1024), (800, 600)] {
        h.run(&json!([{ "call":"ui.resize", "params":{"width":width,"height":height} }])).unwrap();
        let ribbon = rect_of("toolbar").unwrap();
        let finish = rect_of("button:sketch.finish").unwrap();
        let cancel = rect_of("button:sketch.cancel").unwrap();
        assert!(ribbon.contains_rect(finish) && ribbon.contains_rect(cancel), "sketch completion stays reachable at {width} x {height}");
        assert!(finish.height() >= 48.0 && cancel.height() >= 48.0);
        assert!(!finish.intersects(cancel));
        for id in ["view:confirm:ok", "view:confirm:cancel"] {
            let rect = rect_of(id).unwrap();
            assert!(rect.width() >= 48.0 && rect.height() >= 48.0);
            assert!(h.ctx.content_rect().contains_rect(rect));
        }
    }
}

#[test]
fn tablet_folded_ribbon_stays_open_between_finger_taps() {
    let mut h = tablet_box();
    h.run(&json!([{"call":"ui.prefs","params":{"ribbon_tabs_only":true}}])).unwrap();
    assert!(rect_of("ribbon:folded").is_some());
    let tab = rect_of("tab:MODEL").unwrap();
    assert!(tab.height() >= 48.0);
    finger_tap(&mut h, tab.center(), 10);
    assert!(rect_of("ribbon:open").is_some(), "lifting the finger must not close the folded ribbon");
    let create = rect_of("button:sketch.create").unwrap();
    finger_tap(&mut h, create.center(), 11);
    assert!(h.app.dialog.is_some(), "the next finger tap starts the shared Create Sketch action");
    assert!(!h.app.ui.ribbon_open, "starting a command folds the ribbon again");
    h.run(&json!([{"key":"Escape"}])).unwrap();
    let tab = rect_of("tab:MODEL").unwrap();
    finger_tap(&mut h, tab.center(), 12);
    assert!(rect_of("ribbon:open").is_some());
    finger_tap(&mut h, egui::pos2(800.0, 550.0), 13);
    assert!(!h.app.ui.ribbon_open, "a tap outside dismisses the ribbon");
}

#[test]
fn tablet_finger_activates_navigation_while_pencil_mode_is_enabled() {
    let mut h = tablet_box();
    for (width, height) in [(1024, 768), (768, 1024)] {
        h.run(&json!([{"call":"ui.resize","params":{"width":width,"height":height}}])).unwrap();
        h.app.cam.distance *= 3.0;
        h.frames(3);
        let before = h.app.cam.distance;
        let fit = rect_of("nav:slot:fit").unwrap().center();
        finger_tap(&mut h, fit, 30);
        h.frames(40);
        assert!(h.app.cam.distance < before * 0.75, "a finger must activate Fit in Pencil mode at {width} x {height}");
        assert!(!h.app.session.has_selection(), "navigation must not select model geometry");
    }
}

#[test]
fn tablet_pencil_keeps_group_menu_open_when_hover_follow_is_enabled() {
    let mut h = tablet_box();
    h.app.preferences.ribbon_menus_follow_hover = true;
    h.frames(3);
    let group = rect_of("ribbon:section:MODEL:CREATE").unwrap().center();
    pencil_frame(&mut h, egui::TouchPhase::Start, group, true);
    pencil_frame(&mut h, egui::TouchPhase::End, group, true);
    h.frames(3);
    assert!(rect_of("toolbar_dropdown").is_some(), "lifting the Pencil must preserve the opened group menu");
    assert!(rect_of("dropdown:solid.box").is_some(), "shared SolidCraft commands stay reachable");
}

#[test]
fn tablet_header_keeps_input_mode_documents_and_settings_accessible() {
    let mut h = Harness::new();
    h.run(&json!([
        {"call":"ui.home","params":{"open":false}},
        {"call":"ui.prefs","params":{"tablet_layout":true,"pencil_mode":true}},
        {"click":{"handle":"tablet:input_mode"}},
        {"expect":{"prefs":{"pencil_mode":false}}},
        {"click":{"handle":"tablet:input_mode"}},
        {"expect":{"prefs":{"pencil_mode":true}}},
        {"click":{"handle":"tablet:header:documents"}},
        {"expect":{"shown_handles":["tablet:document:0"]}},
        {"key":"Escape"},
        {"click":{"handle":"tablet:header:settings"}},
        {"expect":{"prefs":{"dialog":"General"}}}
    ]))
    .unwrap();
}

#[test]
fn tablet_header_fits_narrow_ipad_windows() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.tablet_layout = true;
    for width in [320, 480, 600] {
        h.run(&json!([{"call":"ui.resize","params":{"width":width,"height":600}}])).unwrap();
        let header = rect_of("tablet:header").unwrap();
        assert!(h.ctx.content_rect().contains_rect(header));
        let mut controls = Vec::new();
        for id in ["tablet:header:home", "tablet:header:file", "tablet:header:documents", "tablet:input_mode", "tablet:header:settings"] {
            let rect = rect_of(id).unwrap();
            assert!(rect.is_finite() && rect.width() >= 48.0 && rect.height() >= 48.0, "{id} at {width}: {rect:?}");
            assert!(header.contains_rect(rect));
            for other in &controls {
                assert!(!rect.intersects(*other), "{id} must not overlap another control at {width}");
            }
            controls.push(rect);
        }
        if let Some(save) = rect_of("tablet:header:save") {
            assert!(header.contains_rect(save));
            assert!(controls.iter().all(|other| !save.intersects(*other)));
        }
    }
}

#[test]
fn tablet_document_menu_keeps_views_and_unsaved_close_protection() {
    let mut h = tablet_box();
    let count = |h: &Harness| solidcraft_ui_egui::documents::views_info(&h.app, h.app.docs.active).len();
    let before = count(&h);
    document_menu_pick(&mut h, "tablet:view:new");
    assert_eq!(count(&h), before + 1);
    document_menu_pick(&mut h, "tablet:view:close");
    assert_eq!(count(&h), before);
    assert!(h.app.session.is_dirty());
    document_menu_pick(&mut h, "tablet:document:close");
    assert_eq!(h.app.docs.closing, Some(h.app.docs.active), "touch closing retains the unsaved-changes prompt");
    h.run(&json!([{"key":"Escape"}])).unwrap();
    assert!(h.app.docs.closing.is_none());
    assert!(h.app.session.is_dirty(), "cancelling close retains the design");
}
