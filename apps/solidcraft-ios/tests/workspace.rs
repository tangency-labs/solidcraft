//! Runs the shared UI against the iPad host's dependencies without compiling
//! the UI crate's full unit-test module or needing a GPU/window.

use serde_json::{Value, json};
use solidcraft_ui_egui::scenario::{Harness, handle_at, rect_of};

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

fn native_mouse_mirror(events: &mut Vec<egui::Event>, phase: egui::TouchPhase, pos: egui::Pos2, cursor: &mut Option<egui::Pos2>) {
    // Match egui-winit: only the first touch owns this mirror; cancellation has no release.
    // End reuses the last cursor position, which can differ from the touch's final sample.
    if matches!(phase, egui::TouchPhase::Start | egui::TouchPhase::Move) {
        *cursor = Some(pos);
        events.push(egui::Event::PointerMoved(pos));
    }
    if matches!(phase, egui::TouchPhase::Start | egui::TouchPhase::End)
        && let Some(pos) = *cursor
    {
        events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: phase == egui::TouchPhase::Start,
            modifiers: egui::Modifiers::NONE,
        });
    }
    if matches!(phase, egui::TouchPhase::End | egui::TouchPhase::Cancel) {
        *cursor = None;
        events.push(egui::Event::PointerGone);
    }
}

fn touch_frame(h: &mut Harness, id: u64, phase: egui::TouchPhase, pos: egui::Pos2, mirror: bool) {
    touch_events(h, &[(id, phase, pos, mirror)]);
}

fn touch_events(h: &mut Harness, contacts: &[(u64, egui::TouchPhase, egui::Pos2, bool)]) {
    use solidcraft_ui_egui::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    let mut input = PointerFrame { native_touch_pointer: true, ..Default::default() };
    let mut events = Vec::new();
    let mut cursor = h.ctx.input(|input| input.pointer.latest_pos());
    for &(id, phase, pos, mirror) in contacts {
        let native_phase = match phase {
            egui::TouchPhase::Start => Phase::Down,
            egui::TouchPhase::Move => Phase::Move,
            egui::TouchPhase::End => Phase::Up,
            egui::TouchPhase::Cancel => Phase::Cancel,
        };
        let mut pointer = PointerEvent::new(Source::Touch, id as i64, native_phase, pos, 0.0);
        pointer.is_primary = mirror;
        input.push(pointer);
        input.note_touch_source(egui::TouchId(id), Source::Touch);
        events.push(egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos, force: None });
        if mirror {
            native_mouse_mirror(&mut events, phase, pos, &mut cursor);
        }
    }
    h.frame_with_input(events, input);
}

fn finger_tap(h: &mut Harness, pos: egui::Pos2, id: u64) {
    touch_frame(h, id, egui::TouchPhase::Start, pos, true);
    touch_frame(h, id, egui::TouchPhase::End, pos, true);
    h.frames(3);
}

fn native_frames(h: &mut Harness, count: usize) {
    for _ in 0..count {
        h.frame_with_input(Vec::new(), solidcraft_ui_egui::input_sources::PointerFrame { native_touch_pointer: true, ..Default::default() });
    }
}

#[derive(Clone, Copy, Debug)]
enum TabletPointer {
    Finger,
    Pencil,
}

impl TabletPointer {
    fn send(self, h: &mut Harness, phase: egui::TouchPhase, at: egui::Pos2) {
        match self {
            Self::Finger => touch_frame(h, 73, phase, at, true),
            Self::Pencil => pencil_frame(h, phase, at, true),
        }
    }

    fn tap(self, h: &mut Harness, at: egui::Pos2) {
        self.send(h, egui::TouchPhase::Start, at);
        self.send(h, egui::TouchPhase::End, at);
        native_frames(h, 3);
    }

    fn handle(self, h: &mut Harness, handle: &str) {
        let rect = rect_of(handle).unwrap_or_else(|| panic!("missing native {self:?} target: {handle}"));
        // A ribbon split button publishes its whole bounds separately from its main action.
        // The middle of those bounds is the divider, not either touch target.
        let at = handle_at(handle).unwrap_or_else(|| panic!("missing native {self:?} action: {handle}"));
        assert!(rect.contains(at) && h.ctx.content_rect().contains(at), "{handle} must be on screen");
        self.tap(h, at);
    }

    fn swipe(self, h: &mut Harness, surface: &str, down: bool) {
        let bounds = rect_of(surface).unwrap_or_else(|| panic!("missing scroll surface {surface}"));
        let top = bounds.top() + 32.0;
        let bottom = bounds.bottom() - 32.0;
        let distance = (bottom - top).min(160.0);
        assert!(distance >= 48.0, "{surface} must leave room for a touch scroll");
        let (from, to) = if down { (top, top + distance) } else { (bottom, bottom - distance) };
        self.send(h, egui::TouchPhase::Start, egui::pos2(bounds.center().x, from));
        for step in 1..=24 {
            self.send(h, egui::TouchPhase::Move, egui::pos2(bounds.center().x, egui::lerp(from..=to, step as f32 / 24.0)));
        }
        self.send(h, egui::TouchPhase::End, egui::pos2(bounds.center().x, to));
        native_frames(h, 24);
    }

    fn reveal(self, h: &mut Harness, handle: &str, surface: &str) -> egui::Rect {
        for down in [false, true] {
            for _ in 0..24 {
                if let Some(rect) = rect_of(handle) {
                    let bounds = rect_of(surface).unwrap();
                    assert!(bounds.contains_rect(rect) && h.ctx.content_rect().contains_rect(rect), "{handle} must be fully visible");
                    assert!(rect.width() >= 48.0 && rect.height() >= 48.0, "{handle} must remain touch-sized");
                    return rect;
                }
                self.swipe(h, surface, down);
            }
        }
        panic!("{self:?} scrolling never exposed {handle}");
    }

    fn open_tools(self, h: &mut Harness) {
        if rect_of("tablet:tools:hide").is_none() {
            self.handle(h, "tablet:tools:tabs");
        }
        assert!(rect_of("tablet:tools:hide").is_some(), "the touch tool list is expanded");
    }

    fn section(self, h: &mut Harness, section: &str) {
        self.open_tools(h);
        // The shared back row is a real widget, not a separately published scenario handle.
        let back_id = egui::Id::unique("touch_section_back");
        if h.ctx.read_response(back_id).is_some() {
            for _ in 0..24 {
                let back = h.ctx.read_response(back_id).expect("expanded section keeps its back row");
                if rect_of("tablet:tools:scroll").unwrap().contains_rect(back.rect) {
                    self.tap(h, back.rect.center());
                    break;
                }
                self.swipe(h, "tablet:tools:scroll", true);
            }
            assert!(h.ctx.read_response(back_id).is_none(), "Back returns to the section overview");
        }
        let handle = format!("tablet:section:{section}");
        self.reveal(h, &handle, "tablet:tools:scroll");
        self.handle(h, &handle);
    }

    fn command_target(self, h: &mut Harness, command: &str) -> String {
        self.open_tools(h);
        let handle = format!("toolbar:{command}");
        if rect_of(&handle).is_none() {
            let section = match command {
                "sketch.create" => "catalog/model/sketch",
                "sketch.finish" | "sketch.cancel" => "catalog/sketch/finish_sketch",
                _ => "catalog/sketch/create",
            };
            self.section(h, section);
            self.reveal(h, &handle, "tablet:tools:scroll");
        }
        handle
    }

    fn command(self, h: &mut Harness, command: &str) {
        let target = self.command_target(h, command);
        self.handle(h, &target);
    }

    fn sheet_pick(self, h: &mut Harness, id: &str) {
        let handle = format!("tablet:sheet:{id}");
        self.reveal(h, &handle, "tablet:sheet:scroll");
        self.handle(h, &handle);
    }

    fn menu_pick(self, h: &mut Harness, id: &str) {
        self.handle(h, "tablet:header:menu");
        self.sheet_pick(h, id);
    }

    fn drag(self, h: &mut Harness, from: egui::Pos2, to: egui::Pos2) {
        self.send(h, egui::TouchPhase::Start, from);
        for step in 1..=4 {
            self.send(h, egui::TouchPhase::Move, from + (to - from) * (step as f32 / 4.0));
        }
        self.send(h, egui::TouchPhase::End, to);
        native_frames(h, 3);
    }

    fn quick_handle(self, h: &mut Harness, handle: &str) {
        let at = handle_at(handle).unwrap_or_else(|| panic!("missing quick {self:?} target: {handle}"));
        match self {
            Self::Finger => touch_events(h, &[(73, egui::TouchPhase::Start, at, true), (73, egui::TouchPhase::End, at, true)]),
            Self::Pencil => pencil_events(h, &[(egui::TouchPhase::Start, at), (egui::TouchPhase::End, at)], true),
        }
        native_frames(h, 3);
    }
}

fn native_design_workspace() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    h.app.preferences.tablet_layout = true;
    h.app.preferences.pencil_mode = true;
    h.app.preferences.touchscreen_navigation = true;
    h.app.preferences.ribbon_tabs_only = false;
    h.call("ui.resize", json!({"width":1024,"height":768}));
    native_frames(&mut h, 3);
    h
}

/// Start the sketch through the touch command list and origin-plane pick used on the iPad.
fn native_create_sketch(h: &mut Harness, pointer: TabletPointer) {
    pointer.command(h, "sketch.create");
    assert!(h.app.dialog.is_some(), "Create Sketch must request a plane");
    let [x, y] = h.at(&json!({"plane":"XY"})).unwrap();
    pointer.tap(h, egui::pos2(x as f32, y as f32));
    native_frames(h, 40);
    assert!(h.app.session.active_sketch.is_some(), "{pointer:?} selects the origin plane");
    assert!(h.app.dialog.is_none());
}

fn native_rectangle(h: &mut Harness, pointer: TabletPointer) {
    pointer.command(h, "sketch.rectangle.two_point");
    assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.rectangle.two_point"));
    let from = sketch_position(h, [-15.0, -10.0]);
    let to = sketch_position(h, [5.0, 5.0]);
    pointer.drag(h, from, to);
}

fn native_circle_target(h: &mut Harness, pointer: TabletPointer) -> String {
    pointer.command_target(h, "sketch.circle.center")
}

fn native_circle(h: &mut Harness, pointer: TabletPointer) {
    let target = native_circle_target(h, pointer);
    pointer.handle(h, &target);
}

#[test]
fn native_ribbon_sketch_workflow_draws_undoes_redoes_and_finishes() {
    for pointer in [TabletPointer::Finger, TabletPointer::Pencil] {
        let mut h = native_design_workspace();
        native_create_sketch(&mut h, pointer);
        let sketch = h.app.session.active_sketch.unwrap();
        let camera = h.app.cam;
        native_rectangle(&mut h, pointer);
        h.run(&json!([{"expect":{"sketch_curves":{"own":4},"errors":0}}])).unwrap();
        assert_eq!(h.app.cam, camera, "{pointer:?} drawing must not navigate");
        pointer.handle(&mut h, "view:confirm:cancel");
        assert!(h.app.tool.is_none());
        assert_eq!(h.app.session.active_sketch, Some(sketch));
        pointer.handle(&mut h, "tablet:header:undo");
        h.run(&json!([{"expect":{"sketch_curves":{"own":0},"errors":0}}])).unwrap();
        pointer.handle(&mut h, "tablet:header:redo");
        h.run(&json!([{"expect":{"sketch_curves":{"own":4},"errors":0}}])).unwrap();
        pointer.command(&mut h, "sketch.finish");
        h.run(&json!([{"expect":{"sketching":false,"tool":null,"dialog":null,"features":1,"errors":0}}])).unwrap();
        assert_eq!(h.app.session.doc.sketch(sketch).unwrap().curves.len(), 4);
        assert!(!h.ctx.input(|input| input.pointer.any_down()));
        assert!(h.app.pointers.contacts().is_empty());
    }
}

#[test]
fn native_ribbon_tool_switch_discards_only_uncommitted_geometry() {
    for pointer in [TabletPointer::Finger, TabletPointer::Pencil] {
        let mut h = native_design_workspace();
        native_create_sketch(&mut h, pointer);
        pointer.command(&mut h, "sketch.rectangle.two_point");
        let first = sketch_position(&mut h, [-15.0, -10.0]);
        pointer.tap(&mut h, first);
        assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 1);
        native_circle(&mut h, pointer);
        assert_eq!(h.app.tool.as_ref().unwrap().cmd, "sketch.circle.center");
        assert!(h.app.tool.as_ref().unwrap().pts.is_empty(), "the rectangle corner must not become the circle centre");
        let centre = sketch_position(&mut h, [-5.0, 0.0]);
        let edge = sketch_position(&mut h, [3.0, 0.0]);
        pointer.drag(&mut h, centre, edge);
        h.run(&json!([{"expect":{"sketch_curves":{"own":1},"errors":0}}])).unwrap();
        pointer.command(&mut h, "sketch.rectangle.two_point");
        assert!(h.app.tool.as_ref().unwrap().pts.is_empty());
        pointer.tap(&mut h, first);
        pointer.handle(&mut h, "view:confirm:cancel");
        assert!(h.app.tool.as_ref().unwrap().pts.is_empty(), "the first Cancel clears the unconfirmed corner");
        pointer.handle(&mut h, "view:confirm:cancel");
        assert!(h.app.tool.is_none(), "the second Cancel puts the tool down");
        h.run(&json!([{"expect":{"sketching":true,"sketch_curves":{"own":1},"errors":0}}])).unwrap();
    }
}

#[test]
fn native_sketch_cancel_and_repeated_sessions_preserve_the_finished_design() {
    let mut h = native_design_workspace();
    native_create_sketch(&mut h, TabletPointer::Finger);
    native_rectangle(&mut h, TabletPointer::Finger);
    TabletPointer::Finger.command(&mut h, "sketch.finish");
    let finished = h.app.session.doc.clone();
    for pointer in [TabletPointer::Pencil, TabletPointer::Finger] {
        native_create_sketch(&mut h, pointer);
        native_rectangle(&mut h, pointer);
        h.run(&json!([{"expect":{"sketch_curves":{"own":4},"errors":0}}])).unwrap();
        pointer.command(&mut h, "sketch.cancel");
        // Cancelled sketches may advance the monotonic id counter (#30199), while the saved
        // geometry, features and metadata must remain identical to the previously finished design.
        let mut after = (*h.app.session.doc).clone();
        assert!(after.next_id >= finished.next_id);
        after.next_id = finished.next_id;
        assert_eq!(after.to_json(), finished.to_json(), "{pointer:?} Cancel keeps the previously finished sketch");
        assert!(h.app.session.active_sketch.is_none());
        assert!(h.app.tool.is_none());
        assert!(h.app.pointers.contacts().is_empty());
        assert!(!h.ctx.input(|input| input.pointer.any_down()));
    }
    native_create_sketch(&mut h, TabletPointer::Pencil);
    native_rectangle(&mut h, TabletPointer::Pencil);
    TabletPointer::Pencil.command(&mut h, "sketch.finish");
    h.run(&json!([{"expect":{"sketching":false,"features":2,"tool":null,"errors":0}}])).unwrap();
}

#[test]
fn native_input_mode_switch_preserves_the_tool_and_confirmed_first_corner() {
    let mut h = native_design_workspace();
    native_create_sketch(&mut h, TabletPointer::Pencil);
    TabletPointer::Pencil.command(&mut h, "sketch.rectangle.two_point");
    let first = sketch_position(&mut h, [-15.0, -10.0]);
    TabletPointer::Pencil.tap(&mut h, first);
    let before = h.app.tool.as_ref().unwrap().pts.clone();
    assert_eq!(before.len(), 1);
    TabletPointer::Finger.menu_pick(&mut h, "input_mode");
    assert!(!h.app.preferences.pencil_mode);
    assert_eq!(h.app.tool.as_ref().unwrap().pts, before);
    let second = sketch_position(&mut h, [5.0, 5.0]);
    TabletPointer::Finger.tap(&mut h, second);
    h.run(&json!([{"expect":{"sketch_curves":{"own":4},"errors":0}}])).unwrap();
    TabletPointer::Finger.menu_pick(&mut h, "input_mode");
    assert!(h.app.preferences.pencil_mode);
    assert_eq!(h.app.tool.as_ref().unwrap().cmd, "sketch.rectangle.two_point");
    let from = sketch_position(&mut h, [10.0, -10.0]);
    let to = sketch_position(&mut h, [20.0, 0.0]);
    TabletPointer::Pencil.drag(&mut h, from, to);
    h.run(&json!([{"expect":{"sketch_curves":{"own":8},"errors":0}}])).unwrap();
    TabletPointer::Finger.command(&mut h, "sketch.finish");
    h.run(&json!([{"expect":{"sketching":false,"tool":null,"errors":0}}])).unwrap();
}

#[test]
fn native_fit_during_a_sketch_tool_preserves_its_confirmed_point() {
    for pointer in [TabletPointer::Finger, TabletPointer::Pencil] {
        let mut h = native_design_workspace();
        native_create_sketch(&mut h, pointer);
        native_rectangle(&mut h, pointer);
        pointer.handle(&mut h, "view:confirm:cancel");
        native_circle(&mut h, pointer);
        let centre = sketch_position(&mut h, [-5.0, 0.0]);
        pointer.tap(&mut h, centre);
        let before = h.app.tool.as_ref().unwrap().pts.clone();
        h.app.cam.distance *= 3.0;
        native_frames(&mut h, 3);
        let distance = h.app.cam.distance;
        TabletPointer::Finger.handle(&mut h, "nav:slot:fit");
        native_frames(&mut h, 40);
        assert!(h.app.cam.distance < distance * 0.75);
        assert_eq!(h.app.tool.as_ref().unwrap().cmd, "sketch.circle.center");
        assert_eq!(h.app.tool.as_ref().unwrap().pts, before, "Fit must not consume the pending centre");
        let edge = sketch_position(&mut h, [2.0, 0.0]);
        pointer.tap(&mut h, edge);
        h.run(&json!([{"expect":{"sketch_curves":{"own":5},"errors":0}}])).unwrap();
        assert!(!h.ctx.input(|input| input.pointer.any_down()));
    }
}

#[test]
fn native_interrupted_ribbon_press_preserves_the_active_sketch_tool() {
    use solidcraft_ui_egui::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    for pointer in [TabletPointer::Finger, TabletPointer::Pencil] {
        for focus_lost in [false, true] {
            let mut h = native_design_workspace();
            native_create_sketch(&mut h, pointer);
            pointer.command(&mut h, "sketch.rectangle.two_point");
            let first = sketch_position(&mut h, [-15.0, -10.0]);
            pointer.tap(&mut h, first);
            let before = h.app.tool.as_ref().unwrap().pts.clone();
            let target = native_circle_target(&mut h, pointer);
            let button = handle_at(&target).unwrap();
            pointer.send(&mut h, egui::TouchPhase::Start, button);
            if focus_lost {
                h.frame_with_input(
                    vec![egui::Event::WindowFocused(false)],
                    PointerFrame { native_touch_pointer: true, lost: true, ..Default::default() },
                );
            } else {
                pointer.send(&mut h, egui::TouchPhase::Cancel, button);
            }
            // A late UIKit release may still include the old widget's mouse mirror.
            let (source, id) = match pointer {
                TabletPointer::Finger => (Source::Touch, 73),
                TabletPointer::Pencil => (Source::Pen, 99),
            };
            let mut late = PointerFrame { native_touch_pointer: true, ..Default::default() };
            late.push(PointerEvent { button: Some(0), ..PointerEvent::new(source, id, Phase::Up, button, 0.0) });
            late.note_touch_source(egui::TouchId(id as u64), source);
            h.frame_with_input(
                vec![
                    egui::Event::WindowFocused(true),
                    egui::Event::Touch {
                        device_id: egui::TouchDeviceId(1),
                        id: egui::TouchId(id as u64),
                        phase: egui::TouchPhase::End,
                        pos: button,
                        force: None,
                    },
                    egui::Event::PointerButton {
                        pos: button,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerGone,
                ],
                late,
            );
            native_frames(&mut h, 3);
            assert_eq!(h.app.tool.as_ref().unwrap().cmd, "sketch.rectangle.two_point", "{pointer:?}, focus_lost={focus_lost}");
            assert_eq!(h.app.tool.as_ref().unwrap().pts, before, "an interrupted ribbon press does not cancel a separately placed point");
            assert!(!h.ctx.input(|input| input.pointer.any_down()));
            native_circle(&mut h, pointer);
            assert_eq!(h.app.tool.as_ref().unwrap().cmd, "sketch.circle.center");
            assert!(h.app.tool.as_ref().unwrap().pts.is_empty());
            h.run(&json!([{"expect":{"sketch_curves":{"own":0},"errors":0}}])).unwrap();
        }
    }
}

#[test]
fn native_selection_and_navigation_after_finish_do_not_restart_a_sketch_tool() {
    for pointer in [TabletPointer::Finger, TabletPointer::Pencil] {
        let mut h = native_design_workspace();
        native_create_sketch(&mut h, pointer);
        native_rectangle(&mut h, pointer);
        let sketch = h.app.session.active_sketch.unwrap();
        let bottom = h.app.session.doc.sketch(sketch).unwrap().curves[0].id.clone();
        pointer.command(&mut h, "sketch.finish");
        let finished = h.app.session.doc.to_json();
        let edge = screen(&mut h, [-5.0, -10.0, 0.0]);
        pointer.tap(&mut h, edge);
        assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::ExternalSketchCurve { sketch, id: bottom }]);
        let selection = h.app.session.selection.clone();
        TabletPointer::Finger.handle(&mut h, "nav:slot:fit");
        native_frames(&mut h, 40);
        assert_eq!(h.app.session.selection, selection, "Fit preserves the finished sketch's selected curve");
        assert_eq!(h.app.session.doc.to_json(), finished);
        assert!(h.app.tool.is_none() && h.app.session.active_sketch.is_none());
        assert!(!h.ctx.input(|input| input.pointer.any_down()));
    }
}

#[test]
fn native_coalesced_ribbon_and_corner_taps_work_without_hover_or_duplicate_actions() {
    for pointer in [TabletPointer::Finger, TabletPointer::Pencil] {
        let mut h = native_design_workspace();
        native_create_sketch(&mut h, pointer);
        let target = pointer.command_target(&mut h, "sketch.rectangle.two_point");
        pointer.quick_handle(&mut h, &target);
        assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.rectangle.two_point"));
        let from = sketch_position(&mut h, [-15.0, -10.0]);
        let to = sketch_position(&mut h, [5.0, 5.0]);
        pointer.drag(&mut h, from, to);
        pointer.quick_handle(&mut h, "view:confirm:cancel");
        assert!(h.app.tool.is_none());
        h.run(&json!([{"expect":{"sketching":true,"sketch_curves":{"own":4},"errors":0}}])).unwrap();
        let target = pointer.command_target(&mut h, "sketch.finish");
        pointer.quick_handle(&mut h, &target);
        h.run(&json!([{"expect":{"sketching":false,"features":1,"tool":null,"dialog":null,"errors":0}}])).unwrap();
        assert!(h.app.pointers.contacts().is_empty());
        assert!(!h.ctx.input(|input| input.pointer.any_down()));
    }
}

fn tablet_sketch_tool(pencil: bool, command: &str) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    h.app.preferences.tablet_layout = true;
    h.app.preferences.pencil_mode = pencil;
    h.app.preferences.touchscreen_navigation = true;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.frames(40);
    h.app.start(command);
    h.frames(3);
    assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some(command));
    h
}

fn sketch_position(h: &mut Harness, point: [f64; 2]) -> egui::Pos2 {
    let [x, y] = h.at(&json!({"sketch":point})).unwrap();
    egui::pos2(x as f32, y as f32)
}

fn finger_drag(h: &mut Harness, id: u64, a: egui::Pos2, b: egui::Pos2) {
    touch_frame(h, id, egui::TouchPhase::Start, a, true);
    for step in 1..=4 {
        touch_frame(h, id, egui::TouchPhase::Move, a + (b - a) * (step as f32 / 4.0), true);
    }
    touch_frame(h, id, egui::TouchPhase::End, b, true);
    h.frames(3);
}

#[test]
fn tablet_finger_drags_sketch_shapes_without_moving_the_camera() {
    for pencil in [true, false] {
        for (command, curves) in [("sketch.rectangle.two_point", 4), ("sketch.circle.center", 1)] {
            let mut h = tablet_sketch_tool(pencil, command);
            let a = sketch_position(&mut h, [-10.0, -8.0]);
            let b = sketch_position(&mut h, [10.0, 8.0]);
            let camera = h.app.cam;
            finger_drag(&mut h, 1, a, b);
            assert_eq!(h.app.cam, camera, "{command}, pencil={pencil}: a drawing finger must not navigate");
            h.run(&json!([{"expect":{"sketch_curves":{"own":curves},"errors":0}}])).unwrap();
            assert!(!h.ctx.input(|input| input.pointer.primary_down()));
        }
    }
}

#[test]
fn tablet_native_shape_drags_do_not_request_the_software_keyboard() {
    for pencil_mode in [true, false] {
        for pointer in [TabletPointer::Finger, TabletPointer::Pencil] {
            for (command, curves) in [("sketch.rectangle.two_point", 4), ("sketch.circle.center", 1)] {
                let mut h = tablet_sketch_tool(pencil_mode, command);
                let from = sketch_position(&mut h, [-10.0, -8.0]);
                let to = sketch_position(&mut h, [10.0, 8.0]);
                let camera = h.app.cam;
                assert!(h.output.ime.is_none(), "starting {command} must not open the keyboard");
                pointer.send(&mut h, egui::TouchPhase::Start, from);
                for step in 0..=4 {
                    if step > 0 {
                        pointer.send(&mut h, egui::TouchPhase::Move, from + (to - from) * (step as f32 / 4.0));
                    }
                    assert!(h.output.ime.is_none(), "{command}, {pointer:?}, pencil={pencil_mode}: the gesture must not request a keyboard");
                    for _ in 0..2 {
                        native_frames(&mut h, 1);
                        assert!(h.output.ime.is_none(), "{command}, {pointer:?}: an idle frame during the held stroke must not request a keyboard");
                    }
                }
                pointer.send(&mut h, egui::TouchPhase::End, to);
                native_frames(&mut h, 4);
                assert!(h.output.ime.is_none());
                assert_eq!(h.app.cam, camera, "the canvas stays fixed through the drag");
                let sketch = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
                assert_eq!(sketch.curves.len(), curves, "the lift commits the shape, rather than leaving a draft");
                assert!(h.app.tool.as_ref().unwrap().pts.is_empty());
            }
        }
    }
}

fn native_pencil_action(h: &mut Harness, action: solidcraft_ui_egui::input_sources::PenAction) {
    use solidcraft_ui_egui::input_sources::PointerFrame;
    let mut input = PointerFrame { native_touch_pointer: true, ..Default::default() };
    input.push_pen_action(action);
    h.frame_with_input(vec![], input);
    native_frames(h, 3);
}

#[test]
fn tablet_native_pencil_hover_previews_without_placing_or_navigating() {
    use solidcraft_ui_egui::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    let mut h = tablet_sketch_tool(true, "sketch.rectangle.two_point");
    let first = sketch_position(&mut h, [-10.0, -8.0]);
    let end = sketch_position(&mut h, [10.0, 8.0]);
    TabletPointer::Pencil.tap(&mut h, first);
    let camera = h.app.cam;
    let input = |phase| {
        let mut frame = PointerFrame { native_touch_pointer: true, ..Default::default() };
        frame.push(PointerEvent::new(Source::Pen, i64::MIN, phase, end, 1.0));
        frame
    };
    h.frame_with_input(vec![], input(Phase::Enter));
    h.frame_with_input(vec![], input(Phase::Move));
    native_frames(&mut h, 2);
    assert_eq!(h.ctx.input(|input| input.pointer.hover_pos()), Some(end));
    assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 1, "hover leaves the placed corner alone");
    assert!(h.app.tool.as_ref().unwrap().hover.is_some(), "the real drawing preview receives the hover");
    assert_eq!(h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().curves.len(), 0);
    assert_eq!(h.app.cam, camera);
    assert!(h.app.pointers.contacts().is_empty());
    assert!(!h.ctx.input(|input| input.pointer.any_down()));
    h.frame_with_input(vec![], input(Phase::Leave));
    assert!(h.ctx.input(|input| input.pointer.hover_pos()).is_none());
    TabletPointer::Pencil.tap(&mut h, end);
    assert_eq!(h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().curves.len(), 4, "only the subsequent tip tap commits");
}

#[test]
fn tablet_native_pencil_barrel_actions_switch_existing_tools_without_geometry_edits() {
    use solidcraft_ui_egui::input_sources::PenAction;
    let mut h = tablet_sketch_tool(true, "sketch.rectangle.two_point");
    native_frames(&mut h, 2);
    native_pencil_action(&mut h, PenAction::ToggleEraser);
    assert_eq!(h.app.tool.as_ref().unwrap().cmd, "sketch.trim");
    native_pencil_action(&mut h, PenAction::ToggleEraser);
    assert_eq!(h.app.tool.as_ref().unwrap().cmd, "sketch.rectangle.two_point");
    h.app.start("sketch.circle.center");
    native_frames(&mut h, 2);
    native_pencil_action(&mut h, PenAction::PreviousTool);
    assert_eq!(h.app.tool.as_ref().unwrap().cmd, "sketch.rectangle.two_point");
    native_pencil_action(&mut h, PenAction::PreviousTool);
    assert_eq!(h.app.tool.as_ref().unwrap().cmd, "sketch.circle.center");
    assert_eq!(h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().curves.len(), 0);
    native_pencil_action(&mut h, PenAction::ToolPalette);
    assert!(h.app.ui.palette_open, "squeeze opens the real command palette");
}

#[test]
fn tablet_native_pencil_shortcuts_preserve_pending_corners_and_focused_text() {
    use solidcraft_ui_egui::input_sources::PenAction;
    let mut h = tablet_sketch_tool(true, "sketch.rectangle.two_point");
    let first = sketch_position(&mut h, [-10.0, -8.0]);
    TabletPointer::Pencil.tap(&mut h, first);
    let points = h.app.tool.as_ref().unwrap().pts.clone();
    for action in [PenAction::ToggleEraser, PenAction::PreviousTool, PenAction::ToolPalette] {
        native_pencil_action(&mut h, action);
        assert_eq!(h.app.tool.as_ref().unwrap().cmd, "sketch.rectangle.two_point");
        assert_eq!(h.app.tool.as_ref().unwrap().pts, points);
        assert!(!h.app.ui.palette_open);
    }
    let field = h.ctx.read_response(egui::Id::unique(("sc_dim", 0usize))).unwrap().rect;
    TabletPointer::Pencil.tap(&mut h, field.center());
    assert!(h.output.ime.is_some());
    native_pencil_action(&mut h, PenAction::ToggleEraser);
    assert!(h.output.ime.is_some(), "a barrel gesture must not dismiss an explicit dimension edit");
    assert_eq!(h.app.tool.as_ref().unwrap().pts, points);
}

#[test]
fn tablet_accessibility_tree_exposes_and_activates_the_real_finish_sketch_button() {
    use egui::accesskit::{Action, ActionRequest, Role, TreeId};
    let mut h = tablet_sketch_tool(true, "sketch.rectangle.two_point");
    let from = sketch_position(&mut h, [-10.0, -8.0]);
    let to = sketch_position(&mut h, [10.0, 8.0]);
    TabletPointer::Finger.drag(&mut h, from, to);
    let sketch_id = h.app.session.active_sketch.unwrap();
    h.ctx.enable_accesskit();
    native_frames(&mut h, 3);
    let tree = h.output.accesskit_update.as_ref().expect("the production UI publishes its semantic tree");
    let (id, node) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Button && node.label() == Some("Finish Sketch") && !node.is_disabled())
        .expect("the actual Finish Sketch control is an accessible button");
    assert!(node.bounds().is_some(), "native VoiceOver needs the real control bounds");
    let action =
        egui::Event::AccessKitActionRequest(ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: *id, data: None });
    h.frame_with_input(vec![action], solidcraft_ui_egui::input_sources::PointerFrame { native_touch_pointer: true, ..Default::default() });
    native_frames(&mut h, 3);
    assert!(h.app.session.active_sketch.is_none(), "activation completes the actual sketch workflow");
    assert!(h.app.tool.is_none());
    assert_eq!(
        h.app.session.doc.features.iter().filter(|feature| matches!(feature.kind, solidcraft_engine::doc::FeatureKind::Sketch { .. })).count(),
        1
    );
    assert_eq!(h.app.session.doc.sketch(sketch_id).unwrap().curves.len(), 4, "the committed sketch survives accessibility activation");
}

#[test]
fn tablet_new_dimension_switches_from_number_pad_to_keyboard_without_losing_the_draft() {
    use solidcraft_ui_egui::input_sources::PointerFrame;
    let mut h = tablet_sketch_tool(false, "sketch.dimension");
    h.app.run("sketch.line", json!({"points":[[10,10],[40,10]],"infer":false,"connect":false})).unwrap();
    native_frames(&mut h, 3);
    let sketch = h.app.session.active_sketch.unwrap();
    let at = sketch_position(&mut h, [25.0, 10.0]);
    TabletPointer::Finger.tap(&mut h, at);
    let [x, y] = h.widget("Keyboard").expect("a new touch dimension exposes its number pad's Keyboard action");
    assert!(h.output.ime.is_none(), "the number pad starts without requesting UIKit's keyboard");
    TabletPointer::Finger.tap(&mut h, egui::pos2(x as f32, y as f32));
    assert!(h.output.ime.is_some(), "Keyboard explicitly requests native text input while the draft remains open");
    assert_eq!(h.app.session.active_sketch, Some(sketch));
    h.frame_with_input(vec![egui::Event::Text("42".into())], PointerFrame { native_touch_pointer: true, ..Default::default() });
    native_frames(&mut h, 3);
    for pressed in [true, false] {
        h.frame_with_input(
            vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }],
            PointerFrame { native_touch_pointer: true, ..Default::default() },
        );
    }
    native_frames(&mut h, 3);
    let sketch = h.app.session.doc.sketch(sketch).unwrap();
    let param = sketch.constraints.iter().find_map(|constraint| constraint.param.as_deref()).expect("Return creates the driving dimension");
    assert_eq!(h.app.session.doc.param(param).unwrap().expr, "42");
    assert_eq!(sketch.curves.len(), 1, "editing preserves the measured line");
    assert!(h.app.session.active_sketch.is_some(), "committing the value keeps the sketch open");
    assert!(h.output.ime.is_none(), "Return closes the inline editor's keyboard");
}

#[test]
fn tablet_native_dimension_field_tap_requests_keyboard_and_commits_typed_rectangle() {
    use solidcraft_ui_egui::input_sources::PointerFrame;
    let input = |h: &mut Harness, events| {
        h.frame_with_input(events, PointerFrame { native_touch_pointer: true, ..Default::default() });
        native_frames(h, 3);
    };
    let key = |h: &mut Harness, key| {
        input(
            h,
            [true, false]
                .map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE })
                .to_vec(),
        );
    };
    for pointer in [TabletPointer::Finger, TabletPointer::Pencil] {
        let mut h = tablet_sketch_tool(true, "sketch.rectangle.two_point");
        let first = sketch_position(&mut h, [-10.0, -8.0]);
        pointer.tap(&mut h, first);
        assert!(h.output.ime.is_none(), "placing a corner does not request the software keyboard");
        let field = h.ctx.read_response(egui::Id::unique(("sc_dim", 0usize))).expect("the Width field is drawn").rect;
        pointer.tap(&mut h, field.center());
        assert!(h.output.ime.is_some(), "an explicit {pointer:?} tap opts into editing the width");
        input(&mut h, vec![egui::Event::Text("30".into())]);
        key(&mut h, egui::Key::Tab);
        input(&mut h, vec![egui::Event::Text("12".into())]);
        key(&mut h, egui::Key::Enter);
        let sketch = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        assert_eq!(sketch.curves.len(), 4, "Return commits the typed rectangle and leaves the sketch open");
        let expressions: Vec<_> = sketch
            .constraints
            .iter()
            .filter_map(|constraint| constraint.param.as_ref())
            .map(|param| h.app.session.doc.param(param).unwrap().expr.as_str())
            .collect();
        assert!(expressions.contains(&"30") && expressions.contains(&"12"), "both typed sizes become driving dimensions: {expressions:?}");
        assert!(h.app.tool.as_ref().unwrap().pts.is_empty());
        assert!(h.output.ime.is_none(), "finishing the shape dismisses its field keyboard");
    }
}

#[test]
fn tablet_sketch_drag_uses_the_lift_position_after_the_last_move() {
    for pen in [false, true] {
        let mut h = tablet_sketch_tool(true, "sketch.rectangle.two_point");
        let a = sketch_position(&mut h, [-10.0, -8.0]);
        let last_move = sketch_position(&mut h, [5.0, 4.0]);
        let release = sketch_position(&mut h, [10.0, 8.0]);
        let camera = h.app.cam;
        for (phase, at) in [(egui::TouchPhase::Start, a), (egui::TouchPhase::Move, last_move), (egui::TouchPhase::End, release)] {
            if pen {
                pencil_frame(&mut h, phase, at, true);
            } else {
                touch_frame(&mut h, 1, phase, at, true);
            }
        }
        h.frames(3);
        assert_eq!(h.app.cam, camera);
        h.run(&json!([{"expect":{"sketch_curves":{"own":4},"errors":0}}])).unwrap();
        let sketch = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        assert!(sketch.points.iter().any(|point| (point.pos.x - 10.0).abs() < 0.001 && (point.pos.y - 8.0).abs() < 0.001));
        if !pen {
            h.run(&json!([{"shot":"ipad-finger-rectangle"}])).unwrap();
        }
    }
}

#[test]
fn native_pencil_cancel_discards_a_dragged_first_corner_before_the_next_shape() {
    use solidcraft_ui_egui::input_sources::PointerFrame;
    for interruption in ["cancel", "lost", "replace"] {
        let mut h = tablet_sketch_tool(true, "sketch.rectangle.two_point");
        let a = sketch_position(&mut h, [-20.0, -15.0]);
        let b = sketch_position(&mut h, [-5.0, -5.0]);
        let fresh_a = sketch_position(&mut h, [5.0, 5.0]);
        let fresh_b = sketch_position(&mut h, [20.0, 15.0]);
        pencil_frame(&mut h, egui::TouchPhase::Start, a, true);
        pencil_frame(&mut h, egui::TouchPhase::Move, b, true);
        assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 1);
        if interruption == "lost" {
            h.frame_with_input(Vec::new(), PointerFrame { lost: true, native_touch_pointer: true, ..Default::default() });
        } else if interruption == "replace" {
            pencil_events(&mut h, &[(egui::TouchPhase::Cancel, b), (egui::TouchPhase::Start, fresh_a)], true);
        } else {
            pencil_frame(&mut h, egui::TouchPhase::Cancel, b, true);
        }
        native_frames(&mut h, 3);
        assert!(h.app.tool.as_ref().unwrap().pts.is_empty(), "the cancelled drag must not leave a first corner: {interruption}");
        h.run(&json!([{"expect":{"sketch_curves":{"own":0},"errors":0}}])).unwrap();
        if interruption != "replace" {
            pencil_frame(&mut h, egui::TouchPhase::Start, fresh_a, true);
        }
        pencil_frame(&mut h, egui::TouchPhase::Move, fresh_b, true);
        pencil_frame(&mut h, egui::TouchPhase::End, fresh_b, true);
        h.run(&json!([{"expect":{"sketch_curves":{"own":4},"errors":0}}])).unwrap();
        let sketch = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        assert!(sketch.points.iter().filter(|point| point.id != "origin").all(|point| point.pos.x >= 4.9 && point.pos.y >= 4.9));
    }
}

#[test]
fn native_pencil_cancel_keeps_a_corner_already_placed_by_a_separate_tap() {
    let mut h = tablet_sketch_tool(true, "sketch.rectangle.two_point");
    let a = sketch_position(&mut h, [-10.0, -8.0]);
    let b = sketch_position(&mut h, [10.0, 8.0]);
    pencil_frame(&mut h, egui::TouchPhase::Start, a, true);
    pencil_frame(&mut h, egui::TouchPhase::End, a, true);
    native_frames(&mut h, 3);
    let before = h.app.tool.as_ref().unwrap().pts.clone();
    assert_eq!(before.len(), 1);
    pencil_frame(&mut h, egui::TouchPhase::Start, b, true);
    pencil_frame(&mut h, egui::TouchPhase::Move, b + egui::vec2(20.0, 0.0), true);
    pencil_frame(&mut h, egui::TouchPhase::Cancel, b, true);
    native_frames(&mut h, 3);
    assert_eq!(h.app.tool.as_ref().unwrap().pts, before, "a previously tapped point is already confirmed");
    h.run(&json!([{"expect":{"sketch_curves":{"own":0},"errors":0}}])).unwrap();
}

#[test]
fn tablet_sketch_finger_drag_can_be_held_longer_than_a_second() {
    let mut h = tablet_sketch_tool(true, "sketch.rectangle.two_point");
    let a = sketch_position(&mut h, [-10.0, -8.0]);
    let b = sketch_position(&mut h, [10.0, 8.0]);
    let camera = h.app.cam;
    touch_frame(&mut h, 1, egui::TouchPhase::Start, a, true);
    touch_frame(&mut h, 1, egui::TouchPhase::Move, b, true);
    h.frames(90);
    touch_frame(&mut h, 1, egui::TouchPhase::End, b, true);
    h.frames(3);
    assert_eq!(h.app.cam, camera);
    h.run(&json!([{"expect":{"sketch_curves":{"own":4},"errors":0}}])).unwrap();
}

#[test]
fn tablet_sketch_two_fingers_cancel_the_pending_drag_and_keep_navigation() {
    for pencil in [true, false] {
        for first_up in [1, 2] {
            let mut h = tablet_sketch_tool(pencil, "sketch.rectangle.two_point");
            let a = sketch_position(&mut h, [-10.0, -8.0]);
            let b = sketch_position(&mut h, [5.0, 4.0]);
            let other = b + egui::vec2(80.0, 40.0);
            let camera = h.app.cam;
            touch_frame(&mut h, 1, egui::TouchPhase::Start, a, true);
            touch_frame(&mut h, 1, egui::TouchPhase::Move, b, true);
            assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 1);
            touch_frame(&mut h, 2, egui::TouchPhase::Start, other, false);
            assert!(h.app.tool.as_ref().unwrap().pts.is_empty(), "the pending first corner was cancelled");
            let moved = b + egui::vec2(25.0, 12.0);
            let spread = other + egui::vec2(55.0, 22.0);
            touch_frame(&mut h, 1, egui::TouchPhase::Move, moved, true);
            touch_frame(&mut h, 2, egui::TouchPhase::Move, spread, false);
            assert_ne!(h.app.cam.target, camera.target, "two fingers pan during a sketch tool");
            assert_ne!(h.app.cam.distance, camera.distance, "two fingers can also zoom");
            let (remaining, at) = if first_up == 1 {
                touch_frame(&mut h, 1, egui::TouchPhase::End, moved, true);
                (2, spread)
            } else {
                touch_frame(&mut h, 2, egui::TouchPhase::End, spread, false);
                (1, moved)
            };
            let camera = h.app.cam;
            touch_frame(&mut h, remaining, egui::TouchPhase::Move, at + egui::vec2(30.0, 0.0), remaining == 1);
            touch_frame(&mut h, remaining, egui::TouchPhase::End, at + egui::vec2(30.0, 0.0), remaining == 1);
            h.frames(3);
            assert_eq!(h.app.cam, camera, "the remaining finger must not start an orbit");
            h.run(&json!([{"expect":{"sketch_curves":{"own":0},"errors":0}}])).unwrap();
            let a = sketch_position(&mut h, [-10.0, -8.0]);
            let b = sketch_position(&mut h, [10.0, 8.0]);
            finger_drag(&mut h, 3, a, b);
            h.run(&json!([{"expect":{"sketch_curves":{"own":4},"errors":0}}])).unwrap();
        }
    }
}

#[test]
fn tablet_sketch_second_finger_tap_in_one_frame_cannot_finish_a_shape() {
    for pencil in [true, false] {
        let mut h = tablet_sketch_tool(pencil, "sketch.rectangle.two_point");
        let a = sketch_position(&mut h, [-10.0, -8.0]);
        let b = sketch_position(&mut h, [10.0, 8.0]);
        touch_frame(&mut h, 1, egui::TouchPhase::Start, a, true);
        touch_frame(&mut h, 1, egui::TouchPhase::Move, b, true);
        let other = b + egui::vec2(80.0, 40.0);
        touch_events(&mut h, &[(2, egui::TouchPhase::Start, other, false), (2, egui::TouchPhase::End, other, false)]);
        let camera = h.app.cam;
        touch_frame(&mut h, 1, egui::TouchPhase::Move, b + egui::vec2(30.0, 0.0), true);
        touch_frame(&mut h, 1, egui::TouchPhase::End, b + egui::vec2(30.0, 0.0), true);
        h.frames(3);
        assert_eq!(h.app.cam, camera);
        assert!(h.app.tool.as_ref().unwrap().pts.is_empty());
        h.run(&json!([{"expect":{"sketch_curves":{"own":0},"errors":0}}])).unwrap();
    }
}

#[test]
fn tablet_sketch_cancel_and_focus_loss_do_not_finish_a_shape() {
    use solidcraft_ui_egui::input_sources::PointerFrame;
    for pencil in [true, false] {
        for lost in [false, true] {
            let mut h = tablet_sketch_tool(pencil, "sketch.rectangle.two_point");
            let a = sketch_position(&mut h, [-10.0, -8.0]);
            let b = sketch_position(&mut h, [10.0, 8.0]);
            touch_frame(&mut h, 1, egui::TouchPhase::Start, a, true);
            touch_frame(&mut h, 1, egui::TouchPhase::Move, b, true);
            if lost {
                h.frame_with_input(Vec::new(), PointerFrame { native_touch_pointer: true, lost: true, ..Default::default() });
            } else {
                touch_frame(&mut h, 1, egui::TouchPhase::Cancel, b, true);
            }
            h.frames(3);
            assert!(h.app.tool.as_ref().unwrap().pts.is_empty());
            assert!(!h.ctx.input(|input| input.pointer.primary_down()));
            h.run(&json!([{"expect":{"sketch_curves":{"own":0},"errors":0}}])).unwrap();
            finger_drag(&mut h, 2, a, b);
            h.run(&json!([{"expect":{"sketch_curves":{"own":4},"errors":0}}])).unwrap();
        }
    }
}

#[test]
fn tablet_sketch_navigation_preserves_previously_placed_tool_points() {
    let mut h = tablet_sketch_tool(true, "sketch.rectangle.two_point");
    let a = sketch_position(&mut h, [-10.0, -8.0]);
    let b = sketch_position(&mut h, [10.0, 8.0]);
    finger_tap(&mut h, a, 1);
    let before = h.app.tool.as_ref().unwrap().pts.clone();
    assert_eq!(before.len(), 1);
    touch_frame(&mut h, 2, egui::TouchPhase::Start, b, true);
    touch_frame(&mut h, 2, egui::TouchPhase::Move, b + egui::vec2(20.0, 0.0), true);
    let other = b + egui::vec2(80.0, 40.0);
    touch_frame(&mut h, 3, egui::TouchPhase::Start, other, false);
    touch_frame(&mut h, 3, egui::TouchPhase::End, other, false);
    touch_frame(&mut h, 2, egui::TouchPhase::End, b, true);
    h.frames(3);
    assert_eq!(h.app.tool.as_ref().unwrap().pts, before);
    h.run(&json!([{"expect":{"sketch_curves":{"own":0},"errors":0}}])).unwrap();
    finger_tap(&mut h, b, 4);
    h.run(&json!([{"expect":{"sketch_curves":{"own":4},"errors":0}}])).unwrap();
}

#[test]
fn native_pencil_takes_over_a_pending_finger_shape_at_its_own_origin() {
    let mut h = tablet_sketch_tool(true, "sketch.rectangle.two_point");
    let finger = sketch_position(&mut h, [-20.0, -15.0]);
    let a = sketch_position(&mut h, [-5.0, -4.0]);
    let b = sketch_position(&mut h, [10.0, 8.0]);
    let camera = h.app.cam;
    touch_frame(&mut h, 1, egui::TouchPhase::Start, finger, true);
    touch_frame(&mut h, 1, egui::TouchPhase::Move, finger + egui::vec2(20.0, 0.0), true);
    pencil_frame(&mut h, egui::TouchPhase::Start, a, false);
    pencil_frame(&mut h, egui::TouchPhase::Move, b, false);
    let origin = h.app.tool.as_ref().unwrap().pts[0].0;
    assert!((origin.x + 5.0).abs() < 0.001 && (origin.y + 4.0).abs() < 0.001, "Pencil origin: {origin:?}");
    pencil_frame(&mut h, egui::TouchPhase::End, b, false);
    touch_frame(&mut h, 1, egui::TouchPhase::End, finger, true);
    h.frames(3);
    assert_eq!(h.app.cam, camera);
    h.run(&json!([{"expect":{"sketch_curves":{"own":4},"errors":0}}])).unwrap();
}

fn document_menu_pick(h: &mut Harness, id: &str) {
    TabletPointer::Finger.handle(h, "tablet:header:documents");
    TabletPointer::Finger.sheet_pick(h, id);
}

fn pencil_frame(h: &mut Harness, phase: egui::TouchPhase, pos: egui::Pos2, mirror: bool) {
    pencil_events(h, &[(phase, pos)], mirror);
}

fn pencil_events(h: &mut Harness, contacts: &[(egui::TouchPhase, egui::Pos2)], mirror: bool) {
    use solidcraft_ui_egui::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    let mut input = PointerFrame { native_touch_pointer: true, ..Default::default() };
    let mut events = Vec::new();
    let mut cursor = h.ctx.input(|input| input.pointer.latest_pos());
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
            native_mouse_mirror(&mut events, phase, pos, &mut cursor);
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
        // A new Pencil stroke away from the previous endpoint ends that chain.
        // Cancelling its preview keeps the committed segment and an empty Line tool.
        assert_eq!(h.app.tool.as_ref().map(|tool| (tool.cmd, tool.pts.len())), Some(("sketch.line", 0)));
        assert!(h.app.pointers.contacts().is_empty(), "the palm and cancelled Pencil have both left");
        TabletPointer::Finger.menu_pick(&mut h, "input_mode");
        h.run(&json!([{"expect":{"prefs":{"pencil_mode":false}}}])).unwrap();
        assert_eq!(h.app.tool.as_ref().map(|tool| (tool.cmd, tool.pts.len())), Some(("sketch.line", 0)), "the menu preserves the cancelled draft");
        let start = point(&mut h, 10.0);
        finger_tap(&mut h, start, 2);
        assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 1, "the finger places the new line's first point");
        h.run(&json!([{"expect":{"sketch_curves":{"own":1},"errors":0}}])).unwrap();
        let c = point(&mut h, 20.0);
        finger_tap(&mut h, c, 3);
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
fn tablet_finger_hold_opens_selection_actions_without_moving_the_model() {
    for pencil_mode in [true, false] {
        let mut h = tablet_box();
        h.app.preferences.pencil_mode = pencil_mode;
        let at = screen(&mut h, [10.0, 5.0, 5.0]);
        finger_tap(&mut h, at, 1);
        assert!(h.app.session.has_selection());
        let camera = h.app.cam;
        let before = h.app.session.doc.clone();
        touch_frame(&mut h, 2, egui::TouchPhase::Start, at, true);
        for _ in 0..50 {
            assert!(
                h.app.viewport.context_menu.is_some() || h.ctx.has_requested_repaint(),
                "a stationary hold must wake the native host, pencil={pencil_mode}"
            );
            native_frames(&mut h, 1);
        }
        assert_eq!(h.app.viewport.context_menu.is_some(), pencil_mode, "only Pencil mode opens the context menu before lift");
        assert!(h.app.viewport.select_other.popup.is_none(), "Finger mode waits for the held contact to lift");
        touch_frame(&mut h, 2, egui::TouchPhase::End, at, true);
        native_frames(&mut h, 3);
        if pencil_mode {
            assert!(h.app.viewport.context_menu.is_some(), "lifting the held finger keeps the Pencil-mode context menu open");
            assert!(h.app.viewport.select_other.popup.is_none());
        } else {
            assert!(h.app.viewport.context_menu.is_none());
            let popup = h.app.viewport.select_other.popup.as_ref().expect("lifting in Finger mode opens Select Other");
            let (index, row) = popup.rows.iter().enumerate().find(|(_, row)| matches!(row.sel, solidcraft_engine::Sel::Body { .. })).unwrap();
            let selected = row.sel.clone();
            assert_ne!(
                h.app.session.selection.as_slice(),
                std::slice::from_ref(&selected),
                "the body differs from the face selected before the hold"
            );
            let target = handle_at(&format!("select_other:{index}")).expect("the body is an actual visible Select Other row");
            finger_tap(&mut h, target, 3);
            assert!(h.app.viewport.select_other.popup.is_none(), "choosing a row closes Select Other");
            assert_eq!(h.app.session.selection, [selected], "a native finger tap selects the body's exact entity");
        }
        assert_eq!(h.app.cam, camera);
        assert_eq!(h.app.session.doc, before);
    }
}

#[test]
fn tablet_finger_hold_wakes_a_quiet_native_window_at_its_deadline() {
    use solidcraft_ui_egui::input_sources::PointerFrame;
    use std::sync::{Arc, Mutex};
    for extra_layout_pass in [false, true] {
        let mut h = tablet_box();
        let at = screen(&mut h, [10.0, 5.0, 5.0]);
        finger_tap(&mut h, at, 1);
        touch_frame(&mut h, 2, egui::TouchPhase::Start, at, true);
        let deadline = h.ctx.input(|input| input.time) + h.ctx.options(|options| options.input_options.max_click_duration);
        let screen = h.ctx.input(|input| input.viewport_rect());
        let mut now = h.ctx.input(|input| input.time) + 1.0 / 60.0;
        let wakeups = Arc::new(Mutex::new(Vec::new()));
        let requests = wakeups.clone();
        h.ctx.set_request_repaint_callback(move |info| requests.lock().unwrap().push(info));
        // Follow callbacks the native host accepts, without more touches or continuous frames.
        for _ in 0..120 {
            wakeups.lock().unwrap().clear();
            let mut raw = egui::RawInput { time: Some(now), screen_rect: Some(screen), ..Default::default() };
            h.app.raw_input_hook_with_input(&h.ctx, &mut raw, PointerFrame { native_touch_pointer: true, ..Default::default() });
            let mut passes = 0;
            let mut out = h.ctx.run_ui(raw, |ui| {
                h.app.logic(ui.ctx());
                h.app.ui(ui);
                if extra_layout_pass && passes == 0 {
                    ui.ctx().request_discard("layout changes while a finger is held");
                }
                passes += 1;
            });
            out.textures_delta.clear();
            if extra_layout_pass {
                assert_eq!(passes, 2);
            }
            if h.app.viewport.context_menu.is_some() {
                assert!(now <= deadline + 0.02, "the quiet host wakes at the hold deadline");
                break;
            }
            // eframe rejects callbacks older than the final pass or its immediate predecessor.
            let current = h.ctx.cumulative_pass_nr();
            let delay = wakeups
                .lock()
                .unwrap()
                .iter()
                .filter(|info| info.current_cumulative_pass_nr == current || info.current_cumulative_pass_nr == current.saturating_sub(1))
                .map(|info| info.delay)
                .min()
                .expect("the native host needs a current repaint callback")
                .as_secs_f64();
            assert!(delay <= (deadline - now).max(0.0) + 0.02, "the host must receive a wakeup for the pending hold: {delay}");
            now += delay.max(1.0 / 60.0);
        }
        assert!(h.app.viewport.context_menu.is_some(), "the stationary finger opens its menu, extra layout pass={extra_layout_pass}");
    }
}

#[test]
fn tablet_finger_hold_never_turns_navigation_cancellation_or_a_palm_into_a_menu() {
    for gesture in ["move", "two_fingers", "cancel", "palm"] {
        let mut h = tablet_box();
        let at = screen(&mut h, [10.0, 5.0, 5.0]);
        let other = at + egui::vec2(30.0, 20.0);
        let click_duration = h.ctx.options(|options| options.input_options.max_click_duration);
        if gesture == "palm" {
            pencil_frame(&mut h, egui::TouchPhase::Start, at, true);
        }
        touch_frame(&mut h, 1, egui::TouchPhase::Start, at, gesture != "palm");
        match gesture {
            "move" => touch_frame(&mut h, 1, egui::TouchPhase::Move, other, true),
            "two_fingers" => {
                touch_frame(&mut h, 2, egui::TouchPhase::Start, other, false);
                touch_frame(&mut h, 2, egui::TouchPhase::End, other, false);
            }
            "cancel" => touch_frame(&mut h, 1, egui::TouchPhase::Cancel, at, true),
            _ => {}
        }
        native_frames(&mut h, 60);
        assert!(h.app.viewport.context_menu.is_none(), "{gesture} must not open selection actions");
        if gesture != "cancel" {
            touch_frame(&mut h, 1, egui::TouchPhase::End, if gesture == "move" { other } else { at }, gesture != "palm");
        }
        if gesture == "palm" {
            pencil_frame(&mut h, egui::TouchPhase::End, at, true);
        }
        native_frames(&mut h, 3);
        assert!(h.app.viewport.context_menu.is_none(), "{gesture}: lifting does not open a delayed menu");
        assert_eq!(h.ctx.options(|options| options.input_options.max_click_duration), click_duration);
        if gesture == "palm" {
            touch_frame(&mut h, 3, egui::TouchPhase::Start, at, true);
            native_frames(&mut h, 60);
            assert!(h.app.viewport.context_menu.is_some(), "an ordinary finger hold still opens actions after the Pencil lifts");
            touch_frame(&mut h, 3, egui::TouchPhase::End, at, true);
        }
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
    let browser_before = h.app.ui.show_browser;
    TabletPointer::Finger.handle(&mut h, "tablet:view.browser");
    assert_ne!(h.app.ui.show_browser, browser_before, "the corner control toggles Browser");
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
    let mut h = native_design_workspace();
    for (width, height) in [(1280, 720), (1024, 768), (768, 1024), (800, 600)] {
        h.run(&json!([{ "call":"ui.resize", "params":{"width":width,"height":height} }])).unwrap();
        TabletPointer::Finger.open_tools(&mut h);
        let tools = rect_of("tablet:tools").unwrap();
        assert!(h.ctx.content_rect().contains_rect(tools), "tool list stays inside {width} x {height}");
        assert!(rect_of("toolbar").is_none(), "the touch host replaces the desktop ribbon band");
        for id in ["tablet:tools:tabs", "tablet:tools:hide", "toolbar:sketch.create"] {
            let rect = rect_of(id).unwrap_or_else(|| panic!("missing {id} at {width} x {height}"));
            assert!(tools.contains_rect(rect), "{id} stays inside the tool list at {width} x {height}: {rect:?}");
            assert!(rect.width() >= 48.0 && rect.height() >= 48.0, "{id} keeps a 48-point touch target: {rect:?}");
        }
        let header = rect_of("tablet:header").unwrap();
        assert!(h.ctx.content_rect().contains_rect(header));
        assert_eq!(rect_of("tablet:header:file"), rect_of("tablet:header:documents"), "File is an alias of the document control");
        let layout = &h.app.universal_panel_frame().unwrap().layout;
        let capacity = solidcraft_ui_egui::panel_runtime::egui_rect(layout.capacity);
        assert!(capacity.top() >= header.bottom(), "panels leave the floating header clear");
        let mut header_buttons = Vec::new();
        for id in ["tablet:header:home", "tablet:header:documents", "tablet:header:workspace", "tablet:header:search", "tablet:header:menu"] {
            let rect = rect_of(id).unwrap();
            assert!(header.contains_rect(rect), "{id} stays inside the header at {width} x {height}");
            assert!(rect.width() >= 48.0 && rect.height() >= 48.0, "{id} keeps a 48-point touch target: {rect:?}");
            for other in &header_buttons {
                assert!(!rect.intersects(*other), "{id} does not overlap another header action");
            }
            header_buttons.push(rect);
        }
        for action in ["undo", "redo"] {
            let id = format!("tablet:header:{action}");
            if let Some(rect) = rect_of(&id) {
                let history = rect_of("tablet:history").unwrap();
                assert!(history.contains_rect(rect) && h.ctx.content_rect().contains_rect(history));
                assert!(!history.intersects(header), "history has its own separate card");
                assert!(rect.width() >= 48.0 && rect.height() >= 48.0);
            } else {
                TabletPointer::Finger.handle(&mut h, "tablet:header:menu");
                TabletPointer::Finger.reveal(&mut h, &format!("tablet:sheet:{action}"), "tablet:sheet:scroll");
                h.run(&json!([{"key":"Escape"}])).unwrap();
            }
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
        TabletPointer::Finger.section(&mut h, "catalog/sketch/finish_sketch");
        TabletPointer::Finger.reveal(&mut h, "toolbar:sketch.cancel", "tablet:tools:scroll");
        let finish = rect_of("toolbar:sketch.finish").unwrap();
        let cancel = rect_of("toolbar:sketch.cancel").unwrap();
        let scroll = rect_of("tablet:tools:scroll").unwrap();
        assert!(scroll.contains_rect(finish) && scroll.contains_rect(cancel), "sketch completion stays reachable at {width} x {height}");
        assert!(finish.width() >= 48.0 && finish.height() >= 48.0 && cancel.width() >= 48.0 && cancel.height() >= 48.0);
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
    TabletPointer::Finger.open_tools(&mut h);
    TabletPointer::Finger.handle(&mut h, "tablet:tools:hide");
    assert!(rect_of("toolbar:sketch.create").is_none(), "tucking hides the command list");
    let tab = rect_of("tablet:tools:tabs").unwrap();
    assert!(tab.width() >= 48.0 && tab.height() >= 48.0);
    finger_tap(&mut h, tab.center(), 10);
    let create = rect_of("toolbar:sketch.create").expect("lifting the finger keeps the tool list open");
    finger_tap(&mut h, create.center(), 11);
    assert!(h.app.dialog.is_some(), "the next finger tap starts the shared Create Sketch action");
    assert!(rect_of("tablet:tools:hide").is_none(), "starting a command tucks the list to free the canvas");
    assert!(h.app.preferences.ribbon_tabs_only, "touch navigation preserves the desktop ribbon preference");
    h.run(&json!([{"key":"Escape"}])).unwrap();
    TabletPointer::Finger.open_tools(&mut h);
    TabletPointer::Finger.handle(&mut h, "tablet:tools:tabs");
    assert!(rect_of("tablet:sheet:tab:MODEL").is_some(), "the tab sheet survives the finger lift");
    let outside = egui::pos2(h.ctx.content_rect().right() - 8.0, h.ctx.content_rect().center().y);
    finger_tap(&mut h, outside, 13);
    assert!(rect_of("tablet:sheet:scroll").is_none(), "a tap outside dismisses the tab sheet");
    assert!(h.app.dialog.is_none() && h.app.tool.is_none(), "dismissing the sheet does not activate a command");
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
    TabletPointer::Pencil.section(&mut h, "catalog/model/create");
    assert!(h.ctx.read_response(egui::Id::unique("touch_section_back")).is_some(), "lifting the Pencil preserves the expanded section");
    TabletPointer::Pencil.reveal(&mut h, "toolbar:solid.box", "tablet:tools:scroll");
    assert!(h.app.dialog.is_none() && h.app.tool.is_none(), "opening a section does not run its first command");
    TabletPointer::Pencil.handle(&mut h, "toolbar:solid.box");
    assert!(h.app.dialog.is_some() || h.app.tool.is_some(), "the next Pencil tap starts the shared Box command");
}

#[test]
fn tablet_header_keeps_input_mode_documents_and_settings_accessible() {
    let mut h = native_design_workspace();
    TabletPointer::Finger.menu_pick(&mut h, "input_mode");
    assert!(!h.app.preferences.pencil_mode);
    TabletPointer::Finger.menu_pick(&mut h, "input_mode");
    assert!(h.app.preferences.pencil_mode);
    TabletPointer::Finger.handle(&mut h, "tablet:header:documents");
    TabletPointer::Finger.reveal(&mut h, "tablet:sheet:document:0", "tablet:sheet:scroll");
    h.run(&json!([{"key":"Escape"}])).unwrap();
    TabletPointer::Finger.menu_pick(&mut h, "preferences");
    h.run(&json!([{"expect":{"prefs":{"dialog":"General"}}}])).unwrap();
}

#[test]
fn tablet_header_fits_narrow_ipad_windows() {
    let mut h = native_design_workspace();
    for width in [320, 480, 600] {
        h.run(&json!([{"call":"ui.resize","params":{"width":width,"height":600}}])).unwrap();
        let header = rect_of("tablet:header").unwrap();
        assert!(h.ctx.content_rect().contains_rect(header));
        assert_eq!(rect_of("tablet:header:file"), rect_of("tablet:header:documents"), "aliases refer to the same button");
        let mut controls = Vec::new();
        for id in ["tablet:header:home", "tablet:header:documents", "tablet:header:workspace", "tablet:header:search", "tablet:header:menu"] {
            let rect = rect_of(id).unwrap();
            assert!(rect.is_finite() && rect.width() >= 48.0 && rect.height() >= 48.0, "{id} at {width}: {rect:?}");
            assert!(header.contains_rect(rect));
            for other in &controls {
                assert!(!rect.intersects(*other), "{id} must not overlap another control at {width}");
            }
            controls.push(rect);
        }
        TabletPointer::Finger.handle(&mut h, "tablet:header:menu");
        for id in ["input_mode", "preferences"] {
            TabletPointer::Finger.reveal(&mut h, &format!("tablet:sheet:{id}"), "tablet:sheet:scroll");
        }
        h.run(&json!([{"key":"Escape"}])).unwrap();
        TabletPointer::Finger.handle(&mut h, "tablet:header:documents");
        TabletPointer::Finger.reveal(&mut h, "tablet:sheet:save", "tablet:sheet:scroll");
        h.run(&json!([{"key":"Escape"}])).unwrap();
    }
}

#[test]
fn tablet_document_menu_keeps_views_and_unsaved_close_protection() {
    let mut h = tablet_box();
    let count = |h: &Harness| solidcraft_ui_egui::documents::views_info(&h.app, h.app.docs.active).len();
    let before = count(&h);
    document_menu_pick(&mut h, "view:new");
    assert_eq!(count(&h), before + 1);
    document_menu_pick(&mut h, "view:close");
    assert_eq!(count(&h), before);
    assert!(h.app.session.is_dirty());
    document_menu_pick(&mut h, "document:close");
    assert_eq!(h.app.docs.closing, Some(h.app.docs.active), "touch closing retains the unsaved-changes prompt");
    h.run(&json!([{"key":"Escape"}])).unwrap();
    assert!(h.app.docs.closing.is_none());
    assert!(h.app.session.is_dirty(), "cancelling close retains the design");
}

#[test]
fn tablet_large_model_remains_selectable_and_undoable_on_mini_and_narrow_windows() {
    // Shared UI/model coverage, not a Metal performance or physical-device memory benchmark.
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    h.app.preferences.tablet_layout = true;
    h.app.preferences.pencil_mode = true;
    h.app.preferences.touchscreen_navigation = true;
    h.app.preferences.ribbon_tabs_only = false;
    for row in 0..8 {
        for column in 0..8 {
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[column*16,row*16,0]})).unwrap();
        }
    }
    h.call("ui.view", json!({"view":"top"}));
    h.app.fit_view();
    native_frames(&mut h, 8);
    h.run(&json!([{"expect":{"bodies":64,"features":64,"errors":0}}])).unwrap();
    let original = h.app.session.doc.clone();
    for (width, height) in [(1133, 744), (744, 1133), (600, 744), (480, 600), (1133, 744)] {
        h.call("ui.resize", json!({"width":width,"height":height}));
        h.app.fit_view();
        native_frames(&mut h, 8);
        let content = h.ctx.content_rect();
        for handle in ["tablet:header:documents", "tablet:header:menu", "tablet:header:workspace", "tablet:header:search", "nav:slot:fit"] {
            let rect = rect_of(handle).unwrap_or_else(|| panic!("missing {handle} at {width} x {height}"));
            assert!(rect.width() >= 48.0 && rect.height() >= 48.0, "{handle} remains touch-sized");
            assert!(content.contains_rect(rect), "{handle} is reachable at {width} x {height}: {rect:?}");
        }
        TabletPointer::Finger.handle(&mut h, "tablet:header:menu");
        for id in ["input_mode", "preferences"] {
            TabletPointer::Finger.reveal(&mut h, &format!("tablet:sheet:{id}"), "tablet:sheet:scroll");
        }
        h.run(&json!([{"key":"Escape"}])).unwrap();
        let edge = screen(&mut h, [5.0, 0.0, 10.0]);
        assert!(content.contains(edge), "the fitted model remains in the current window");
        finger_tap(&mut h, edge, 900);
        assert!(
            matches!(h.app.session.selection.as_slice(), [solidcraft_engine::Sel::Edge { .. }]),
            "native finger picking still selects a model edge after resizing {width} x {height}: {:?}",
            h.app.session.selection
        );
        h.app.run("select.clear", json!({})).unwrap();
        native_frames(&mut h, 3);
        for (action, bodies) in [("undo", 63), ("redo", 64)] {
            let header = format!("tablet:header:{action}");
            let target = if rect_of(&header).is_some() {
                header
            } else {
                TabletPointer::Finger.handle(&mut h, "tablet:header:menu");
                let target = format!("tablet:sheet:{action}");
                TabletPointer::Finger.reveal(&mut h, &target, "tablet:sheet:scroll");
                target
            };
            let rect = rect_of(&target).unwrap_or_else(|| panic!("missing history action {target} at width {width}"));
            assert!(content.contains_rect(rect) && rect.width() >= 48.0 && rect.height() >= 48.0);
            TabletPointer::Finger.handle(&mut h, &target);
            h.run(&json!([{"expect":{"bodies":bodies,"features":bodies,"errors":0}}])).unwrap();
        }
        assert_eq!(*h.app.session.doc, *original, "redo restores the complete parametric model at {width} x {height}");
        assert!(!h.ctx.input(|input| input.pointer.any_down()));
        assert!(h.app.pointers.contacts().is_empty());
    }
}
