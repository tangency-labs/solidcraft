//! Layout checks over every toolbar command, headless (see `solidcraft_ui_egui::scenario`):
//! each command's dialog opens at the right edge within its width limits, and every window fits on screen.

use serde_json::{Value, json};
use solidcraft_ui_egui::scenario::{Harness, check, rect_of};

/// A box body (its sketch finished) to give feature dialogs something to work on.
fn harness() -> Harness {
    let mut h = Harness::new();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 10})),
    ] {
        h.call("engine.execute", json!({"command": id, "params": p}));
    }
    h.frames(3);
    h
}

/// These tests and the scenarios name English words, whatever the PC's language (#10297).
#[test]
fn the_harness_takes_english_as_the_system_language() {
    let h = Harness::new();
    assert_eq!(h.app.preferences.language, solidcraft_ui_text::SYSTEM);
    assert_eq!(solidcraft_ui_text::effective_language(&h.app.preferences.language), "en");
}

#[test]
fn every_dialog_opens_at_the_right_within_its_width_limits() {
    let mut bad = Vec::new();
    let mut seen = 0;
    for spec in solidcraft_engine_app::command_specs() {
        if spec.tab.is_empty() || spec.tab == "SKETCH" {
            continue;
        }
        let mut h = harness();
        h.call("ui.start", json!({"command": spec.id}));
        h.frames(4);
        if h.app.dialog.is_some() {
            seen += 1;
            // Wide cards use the kit's bounded table/timeline width.
            let w = rect_of("dialog:outer").map_or(0.0, |r| r.width());
            let limits = if matches!(spec.id, "config.table" | "config.configure" | "motion.study") {
                let width = solidcraft_theme::Tokens::get().form_card_width * 3.0;
                json!({"min":width - 4.0,"max":width + 2.0})
            } else if w > 400.0 {
                json!({"min":480,"max":562})
            } else {
                json!({"min":260,"max":382})
            };
            if let Err(e) = check(&mut h, &json!({ "dialog_docked": limits })) {
                bad.push(format!("{}: {e}", spec.id));
            }
        }
        if let Err(e) = check(&mut h, &json!({"windows_fit": {"max_width": 900}})) {
            bad.push(format!("{}: {e}", spec.id));
        }
    }
    assert!(seen > 20, "only {seen} commands opened a dialog");
    assert!(bad.is_empty(), "{} problems:\n{}", bad.len(), bad.join("\n"));
}

/// Windows that are not command dialogs: each fits on screen.
#[test]
fn other_windows_fit_on_screen() {
    let mut bad = Vec::new();
    let opens: [(&str, Value); 3] = [("ui.help", json!({"item": "about"})), ("ui.key", json!({"key": "S"})), ("ui.prefs", json!({"open": true}))];
    for (m, p) in opens {
        let mut h = harness();
        h.call(m, p.clone());
        h.frames(4);
        if let Err(e) = check(&mut h, &json!({"windows_fit": {"max_width": 900}})) {
            bad.push(format!("{m} {p}: {e}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The docked ribbon reserves the same space in both themes and at narrow widths. The
/// existing panel menus and S box remain usable through the new painted hit targets.
#[test]
fn docked_ribbon_geometry_and_search() {
    use solidcraft_ui_egui::{scenario::handle_at, toolbar};
    for theme in ["light", "dark"] {
        let mut h = harness();
        h.call("ui.set", json!({"layout":"docked"}));
        h.app.preferences.theme = theme.into();
        for width in [1600.0, 640.0, 320.0] {
            h.call("ui.resize", json!({"width":width,"height":1000}));
            h.frames(4);
            let ribbon = rect_of("toolbar").unwrap();
            let workspace = rect_of("ribbon:workspace").unwrap();
            let search = rect_of("ribbon:search").unwrap();
            assert_eq!(ribbon.top(), toolbar::APP_BAR_HEIGHT);
            assert_eq!(ribbon.height(), 117.0);
            assert_eq!(ribbon.width(), width);
            assert_eq!(workspace.width(), 88.0);
            assert_eq!(workspace.top(), ribbon.top());
            assert_eq!(workspace.bottom(), ribbon.bottom() - 1.0);
            assert_eq!(toolbar::TAB_ROW_HEIGHT, 30.0);
            assert_eq!(search.height(), 22.0);
            assert_eq!(search.top(), ribbon.top() + 4.0);
            assert_eq!(search.right(), ribbon.right() - 4.0);
            assert_eq!(search.center().y, ribbon.top() + 15.0);
            let t = solidcraft_theme::Tokens::get();
            let (hint_width, key_width) = h.ctx.fonts_mut(|fonts| {
                (
                    fonts
                        .layout_no_wrap(
                            solidcraft_ui_text::tr_label("Search commands").to_owned(),
                            egui::FontId::proportional(t.font_button),
                            t.form_dim,
                        )
                        .size()
                        .x,
                    fonts.layout_no_wrap("S".to_owned(), egui::FontId::monospace(t.font_small), t.form_dim).size().x,
                )
            });
            // Two outer paddings, two item gaps, and total keycap padding: the shared pill
            // padding (`space_10`) applies closed too, as in every other search field (#22642).
            assert_eq!(search.width(), (hint_width + key_width + t.space_16 + t.space_4 * 4.0 + t.space_10 + t.space_2).ceil());
            assert!(ribbon.contains_rect(search));
            assert!(search.left() > workspace.right());
            assert!(h.app.viewport.rect.unwrap().top() < ribbon.bottom(), "the ribbon overlays the viewport");
            h.step(&json!({"click":{"handle":"ribbon:search"}})).unwrap();
            assert!(h.app.ui.palette_open);
            h.frames(10);
            let field = rect_of("ribbon:search").unwrap();
            assert_eq!(field.width(), 520.0_f32.min(width - 8.0));
            assert_eq!(field.height(), 40.0);
            assert_eq!(field.right(), search.right());
            assert_eq!(Some(field), rect_of("shortcut:search"));
            assert_eq!(Some(field), rect_of("palette:search"));
            let popup = rect_of("ribbon:search_popup").unwrap();
            assert_eq!(popup.top(), field.bottom() + solidcraft_theme::Tokens::get().space_6);
            assert_eq!(popup.x_range(), field.x_range());
            assert!(popup.top() >= search.bottom());
            assert!(popup.left() <= search.left());
            h.step(&json!({"key":"Escape"})).unwrap();
            assert!(!h.app.ui.palette_open);
            h.frames(10);
            assert_eq!(rect_of("ribbon:search").unwrap(), search);
            h.step(&json!({"key":"S"})).unwrap();
            assert!(h.app.ui.palette_open);
            h.frames(10);
            assert_eq!(rect_of("ribbon:search_popup").unwrap().min, popup.min);
            h.step(&json!({"key":"Escape"})).unwrap();
            h.frames(10);
        }
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        h.frames(4);
        let button = rect_of("button:solid.extrude").unwrap();
        assert_eq!(button.height(), 60.0);
        assert!(button.width() >= 54.0);
        let section = rect_of("ribbon:section:MODEL:CREATE").unwrap();
        assert_eq!(section.height(), 20.0);
        assert!(section.top() > button.bottom());
        assert_eq!(section.bottom(), rect_of("toolbar").unwrap().bottom() - 4.0);
        assert_eq!(handle_at("panel:MODEL:CREATE"), handle_at("ribbon:section:MODEL:CREATE"));
        h.step(&json!({"click":{"handle":"ribbon:section:MODEL:CREATE"}})).unwrap();
        assert!(rect_of("toolbar_dropdown").is_some());
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"click":{"handle":"ribbon:workspace"}})).unwrap();
        assert!(h.app.viewport.context_menu.is_some());
    }
}

#[test]
fn finish_sketch_stays_at_the_right_when_groups_collapse() {
    use solidcraft_ui_egui::scenario::{count_of, handle_at};
    for layout in ["docked", "floating"] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout":layout}));
        h.call("engine.execute", json!({"command":"sketch.create","params":{"plane":"XY"}}));
        for width in [1600.0, 640.0, 320.0] {
            h.call("ui.resize", json!({"width":width,"height":1000}));
            h.frames(5);
            let ribbon = rect_of("toolbar").unwrap();
            let exit = rect_of("ribbon:section:SKETCH:FINISH SKETCH").unwrap();
            let finish = rect_of("button:sketch.finish").unwrap();
            // Finish follows the last sketch panel; once panels spill into the » menu it sits at
            // the right end, after it.
            if count_of("toolbar_more").unwrap_or(0.0) > 0.0 {
                assert_eq!(exit.right(), ribbon.right() - 4.0, "{layout} at {width}");
            } else {
                assert!(exit.right() <= ribbon.right() - 4.0, "{layout} at {width}");
                let last = rect_of("panel:SKETCH:CONFIGURE").or_else(|| rect_of("panel:SKETCH:REFERENCE")).unwrap();
                let group = rect_of("panel:SKETCH:FINISH SKETCH").unwrap();
                assert!(group.left() - last.right() < 16.0, "{layout} at {width}: Finish follows the last panel");
            }
            assert!(ribbon.contains_rect(finish));
            assert!(finish.bottom() < exit.top());
            assert!(handle_at("tab:SKETCH").is_some(), "the selected contextual tab scrolls into view");
        }
        h.step(&json!({"click":{"handle":"button:sketch.finish"}})).unwrap();
        assert!(h.app.session.active_sketch.is_none());
    }
}

/// Native iPad layout contracts: logical points, system safe areas and the same content scope
/// as the host. Input dispatch, commands, layout and hit targets remain the production paths.
mod ipad {
    use super::*;
    use egui::{Pos2, Rect, Vec2, vec2};
    use solidcraft_ui_egui::input_sources::{Phase, PointerEvent, PointerFrame, Source};

    // Representative mini, 11-inch and 13-inch logical sizes, in both orientations.
    const SIZES: [(f32, f32); 6] = [(744.0, 1133.0), (1133.0, 744.0), (834.0, 1194.0), (1194.0, 834.0), (1032.0, 1376.0), (1376.0, 1032.0)];

    struct Ipad {
        h: Harness,
        size: Vec2,
        bottom: f32,
    }

    impl Ipad {
        fn new(width: f32, height: f32) -> Self {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.preferences.tablet_layout = true;
            h.app.preferences.pencil_mode = true;
            h.app.preferences.touchscreen_navigation = true;
            h.app.preferences.ribbon_tabs_only = false;
            h.app.preferences.language = "de".into();
            let mut ipad = Self { h, size: vec2(width, height), bottom: 20.0 };
            ipad.frames(5);
            ipad
        }

        fn frame(&mut self, events: Vec<egui::Event>, input: PointerFrame) {
            let mut raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                safe_area_insets: Some(egui::SafeAreaInsets(egui::epaint::MarginF32 { top: 24.0, bottom: self.bottom, ..Default::default() })),
                time: Some(self.h.ctx.input(|input| input.time) + 1.0 / 60.0),
                events,
                ..Default::default()
            };
            self.h.app.raw_input_hook_with_input(&self.h.ctx, &mut raw, input);
            let mut out = self.h.ctx.run_ui(raw, |ui| {
                self.h.app.logic(ui.ctx());
                let content = ui.ctx().content_rect();
                ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
                    ui.set_clip_rect(content);
                    self.h.app.ui(ui);
                });
            });
            out.textures_delta.clear();
            self.h.output = out.platform_output;
            self.h.shapes = out.shapes;
        }

        fn frames(&mut self, count: usize) {
            for _ in 0..count {
                self.frame(Vec::new(), PointerFrame { native_touch_pointer: true, ..Default::default() });
            }
        }

        fn resize(&mut self, width: f32, height: f32) {
            self.size = vec2(width, height);
            self.frames(5);
        }

        fn target(&self, handle: &str) -> Rect {
            let rect = rect_of(handle).unwrap_or_else(|| panic!("missing {handle} at {:?}", self.size));
            assert!(self.h.ctx.content_rect().contains_rect(rect), "{handle} is clipped at {:?}: {rect:?}", self.size);
            assert!(rect.width() >= 48.0 && rect.height() >= 48.0, "{handle} is not a 48 pt touch target: {rect:?}");
            rect
        }

        fn tap(&mut self, handle: &str) {
            self.tap_at(self.target(handle).center());
        }

        fn tap_at(&mut self, pos: Pos2) {
            for (phase, native_phase, pressed) in [(egui::TouchPhase::Start, Phase::Down, true), (egui::TouchPhase::End, Phase::Up, false)] {
                let mut input = PointerFrame { native_touch_pointer: true, ..Default::default() };
                input.push(PointerEvent::new(Source::Touch, 1, native_phase, pos, 0.0));
                input.note_touch_source(egui::TouchId(1), Source::Touch);
                let mut events = vec![egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos, force: None }];
                if pressed {
                    events.push(egui::Event::PointerMoved(pos));
                }
                events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
                if !pressed {
                    events.push(egui::Event::PointerGone);
                }
                self.frame(events, input);
            }
            self.frames(3);
        }

        fn rectangle(&mut self) {
            self.h.app.run("sketch.create", json!({"plane":"XY", "name":"S"})).unwrap();
            self.h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0], "p1":[40,30]})).unwrap();
            self.frames(5);
        }
    }

    fn disjoint(rects: &[Rect]) {
        for (index, rect) in rects.iter().enumerate() {
            for other in &rects[..index] {
                assert!(!rect.intersects(*other), "touch targets overlap: {rect:?} and {other:?}");
            }
        }
    }

    #[test]
    fn german_chrome_keeps_touch_targets_separate_inside_each_device_safe_area() {
        for (width, height) in SIZES {
            let mut ipad = Ipad::new(width, height);
            ipad.h.app.session.doc_mut().name = "Montagevorrichtung – verstellbare Anschlagplatte für Präzisionsbohrungen".into();
            ipad.frames(3);
            let header = rect_of("tablet:header").unwrap();
            let controls = [
                "tablet:header:home",
                "tablet:header:file",
                "tablet:header:save",
                "tablet:header:undo",
                "tablet:header:redo",
                "tablet:header:documents",
                "tablet:input_mode",
                "tablet:header:settings",
            ]
            .map(|handle| ipad.target(handle));
            assert!(controls.iter().all(|rect| header.contains_rect(*rect)));
            disjoint(&controls);
            let nav = ["fit", "home", "selection_mode", "visual_style", "display"].map(|id| ipad.target(&format!("nav:slot:{id}")));
            disjoint(&nav);
            assert!(header.top() >= 24.0);
            let ribbon = rect_of("toolbar").unwrap();
            assert!(ipad.h.ctx.content_rect().contains_rect(ribbon));
            let capacity = solidcraft_ui_egui::panel_runtime::egui_rect(ipad.h.app.universal_panel_frame().unwrap().layout.capacity);
            assert!(capacity.top() >= ribbon.bottom(), "panels must not cover the ribbon");
            ipad.tap("tablet:input_mode");
            assert!(!ipad.h.app.preferences.pencil_mode, "the visible German mode control accepts a finger tap");
        }
    }

    #[test]
    fn sketch_finish_and_cancel_remain_distinct_and_operable_in_both_orientations() {
        for (width, height) in SIZES {
            let mut ipad = Ipad::new(width, height);
            ipad.rectangle();
            let ribbon = rect_of("toolbar").unwrap();
            let finish = ipad.target("button:sketch.finish");
            let cancel = ipad.target("button:sketch.cancel");
            assert!(ribbon.contains_rect(finish) && ribbon.contains_rect(cancel));
            disjoint(&[finish, cancel]);
            ipad.tap("button:sketch.finish");
            assert!(ipad.h.app.session.active_sketch.is_none());
            let saved = ipad.h.app.session.doc.to_json();
            ipad.h.app.run("sketch.edit", json!({"sketch":"S"})).unwrap();
            ipad.h.app.run("sketch.line", json!({"points":[[0,50],[30,50]], "infer":false})).unwrap();
            ipad.resize(height, width);
            disjoint(&[ipad.target("view:confirm:ok"), ipad.target("view:confirm:cancel")]);
            ipad.tap("button:sketch.cancel");
            assert!(ipad.h.app.session.active_sketch.is_none());
            assert_eq!(ipad.h.app.session.doc.to_json(), saved, "Cancel restores this sketch edit, at {width} x {height}");
        }
    }

    #[test]
    fn document_menu_with_a_long_german_name_repositions_after_rotation() {
        for (width, height) in SIZES.into_iter().step_by(2) {
            let mut ipad = Ipad::new(width, height);
            ipad.h.app.session.doc_mut().name = "Schweißvorrichtung mit austauschbaren Positionieranschlägen und Sicherheitsabdeckung".into();
            ipad.frames(3);
            ipad.tap("tablet:header:documents");
            let document = ipad.target("tablet:document:0");
            let browser = ipad.target("tablet:view.browser");
            let history = ipad.target("tablet:view.timeline");
            disjoint(&[document, browser, history]);
            ipad.resize(height, width);
            disjoint(&[ipad.target("tablet:document:0"), ipad.target("tablet:view.browser"), ipad.target("tablet:view.timeline")]);
            let before = ipad.h.app.ui.show_browser;
            ipad.tap("tablet:view.browser");
            assert_eq!(ipad.h.app.ui.show_browser, !before, "the menu remains interactive after rotation");
            assert_eq!(ipad.h.app.docs.active, 0, "the adjacent document row must not receive the tap");
        }
    }

    #[test]
    fn active_dimension_toggles_identically_from_the_full_ribbon_and_the_collapsed_mini_group() {
        for (collapsed, ends_tool) in [(false, true), (true, true), (false, false), (true, false)] {
            let mut ipad = if collapsed { Ipad::new(1133.0, 744.0) } else { Ipad::new(1376.0, 1032.0) };
            ipad.h.app.preferences.language = "en".into();
            ipad.h.app.preferences.ribbon_click_ends_tool = ends_tool;
            ipad.h.app.preferences.ribbon_menus_skip_pinned = false;
            ipad.rectangle();
            let sketch = ipad.h.app.session.active_sketch;
            let before = ipad.h.app.session.doc.to_json();
            for activation in 0..2 {
                if collapsed {
                    assert!(rect_of("button:sketch.dimension").is_none(), "the mini must exercise the collapsed group, not a full command button");
                    let group =
                        solidcraft_ui_egui::scenario::handle_at("collapsed:SKETCH:CONSTRAIN").expect("the mini constraint group is collapsed");
                    ipad.tap_at(group);
                    let menu = rect_of("toolbar_dropdown").expect("the native finger tap opens the constraint group");
                    let command = rect_of("dropdown:sketch.dimension").expect("the shared group menu contains Dimension");
                    assert!(menu.contains_rect(command) && ipad.h.ctx.content_rect().contains_rect(command));
                    ipad.tap_at(command.center());
                    assert!(rect_of("toolbar_dropdown").is_none(), "choosing a command closes the menu");
                } else {
                    ipad.tap("button:sketch.dimension");
                }
                let expected = if activation == 0 || !ends_tool { Some("sketch.dimension") } else { None };
                assert_eq!(
                    ipad.h.app.tool.as_ref().map(|tool| tool.cmd),
                    expected,
                    "collapsed {collapsed}, preference {ends_tool}, activation {activation}"
                );
                assert_eq!(ipad.h.app.session.active_sketch, sketch, "ending the dimension tool keeps the sketch open");
                assert_eq!(ipad.h.app.session.doc.to_json(), before, "starting or ending a tool does not alter its geometry");
            }
        }
    }

    #[test]
    fn inline_dimension_and_its_answers_stay_reachable_when_the_keyboard_reduces_the_view() {
        for ((width, height), saved_folded) in SIZES.into_iter().flat_map(|size| [false, true].map(|folded| (size, folded))) {
            let mut ipad = Ipad::new(width, height);
            ipad.h.app.preferences.ribbon_tabs_only = saved_folded;
            ipad.h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            let line = ipad.h.app.run("sketch.line", json!({"points":[[0,0],[30,0]], "infer":false})).unwrap()["curves"][0].clone();
            ipad.h.app.run("sketch.dimension", json!({"entities":[line], "value":30})).unwrap();
            let sketch = ipad.h.app.session.active_sketch.unwrap();
            let param = ipad.h.app.session.doc.sketch(sketch).unwrap().constraints.iter().find_map(|constraint| constraint.param.clone()).unwrap();
            ipad.h.call("ui.view", json!({"view":"top"}));
            ipad.frames(40);
            // A real finger action makes the value editor use the same number pad as iPad.
            ipad.tap("nav:slot:fit");
            assert!(matches!(ipad.h.app.pointers.latest(), Some((Source::Touch, _))), "the native tap retains its touch source between frames");
            let ribbon_height = rect_of("toolbar").unwrap().height();
            let original = ipad.h.app.session.doc.param(&param).unwrap().expr.clone();
            for commit in [false, true] {
                solidcraft_ui_egui::dim_view::edit_param(&ipad.h.app, &param);
                ipad.frames(5);
                assert!(solidcraft_ui_egui::dim_view::editing());
                // Touch editing starts with SolidCraft's number pad. Only its Keyboard key
                // asks UIKit for the system keyboard whose insets are simulated below.
                // The app's language scope ends with the frame; resolve its saved language here.
                let locale = solidcraft_ui_text::Locale::for_language(&ipad.h.app.preferences.language);
                let keyboard_handle = format!("dialog:button::{}", locale.text("ui.number_pad_keyboard"));
                let keyboard = rect_of(&keyboard_handle).expect("the inline number pad offers the system keyboard");
                assert!(ipad.h.ctx.content_rect().contains_rect(keyboard), "the number pad's Keyboard key is reachable");
                assert!(keyboard.width() >= 44.0 && keyboard.height() >= 44.0, "the pad key is a native-size touch target: {keyboard:?}");
                assert!(ipad.h.output.ime.is_none(), "the number pad must not request the system keyboard");
                ipad.tap_at(keyboard.center());
                assert!(solidcraft_ui_egui::dim_view::editing(), "switching keyboards does not answer the value editor");
                assert!(rect_of(&keyboard_handle).is_none(), "the system keyboard replaces the number pad");
                assert!(ipad.h.output.ime.is_some(), "the explicit Keyboard tap requests native text input");
                // The mini landscape keyboard includes its 56 pt native Paste accessory.
                // It leaves only 301 pt above the keyboard, including the status/app bars.
                ipad.bottom = if width > height { 443.0 } else { 340.0 };
                ipad.frames(5);
                let editor = ipad.h.ctx.memory(|memory| memory.area_rect(egui::Id::unique("sc_dim_edit_area"))).unwrap();
                assert!(ipad.h.ctx.content_rect().contains_rect(editor), "the keyboard clips the value field: {width} x {height}, {editor:?}");
                disjoint(&[editor, ipad.target("view:confirm:ok"), ipad.target("view:confirm:cancel")]);
                assert_eq!(ipad.h.app.preferences.ribbon_tabs_only, saved_folded, "keyboard avoidance must not change the saved ribbon choice");
                let keyboard_bottom = ipad.bottom;
                ipad.bottom = 20.0;
                ipad.frames(5);
                assert!(solidcraft_ui_egui::dim_view::editing(), "hiding the keyboard does not answer the value editor");
                assert_eq!(rect_of("toolbar").unwrap().height(), ribbon_height, "the ribbon restores even while its value editor stays open");
                ipad.bottom = keyboard_bottom;
                ipad.frames(5);
                ipad.frame(vec![egui::Event::Text("45".into())], PointerFrame { native_touch_pointer: true, ..Default::default() });
                ipad.tap(if commit { "view:confirm:ok" } else { "view:confirm:cancel" });
                assert_eq!(ipad.h.app.session.active_sketch, Some(sketch));
                assert_eq!(ipad.h.app.session.doc.param(&param).unwrap().expr, if commit { "45" } else { original.as_str() });
                assert!(!solidcraft_ui_egui::dim_view::editing());
                ipad.bottom = 20.0;
                ipad.frames(5);
                assert_eq!(ipad.h.ctx.content_rect().bottom(), height - 20.0, "keyboard dismissal restores the full safe area");
                assert_eq!(ipad.h.ctx.viewport_rect().size(), vec2(width, height), "the drawable surface was not resized");
                assert_eq!(ipad.h.app.preferences.ribbon_tabs_only, saved_folded);
                assert_eq!(rect_of("toolbar").unwrap().height(), ribbon_height, "keyboard dismissal restores the saved ribbon layout");
            }
        }
    }

    #[test]
    fn an_open_feature_dialog_survives_rotation_and_has_a_reachable_touch_cancel() {
        for (width, height) in SIZES.into_iter().step_by(2) {
            let mut ipad = Ipad::new(width, height);
            ipad.rectangle();
            ipad.h.app.run("sketch.finish", json!({})).unwrap();
            let before = ipad.h.app.session.doc.to_json();
            ipad.h.app.start("solid.extrude");
            for (w, h) in [(width, height), (height, width), (width, height)] {
                ipad.resize(w, h);
                assert!(ipad.h.app.dialog.is_some());
                let dialog = rect_of("dialog:outer").unwrap();
                assert!(ipad.h.ctx.content_rect().contains_rect(dialog), "feature dialog is clipped after {w} x {h}: {dialog:?}");
                disjoint(&[dialog, ipad.target("view:confirm:ok"), ipad.target("view:confirm:cancel")]);
            }
            ipad.tap("view:confirm:cancel");
            assert!(ipad.h.app.dialog.is_none());
            assert_eq!(ipad.h.app.session.doc.to_json(), before, "rotation and cancellation do not apply the feature preview");
        }
    }

    #[test]
    fn mini_extrude_can_be_applied_or_cancelled_above_the_keyboard_and_paste_accessory() {
        for (saved_folded, commit) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut ipad = Ipad::new(1133.0, 744.0);
            ipad.h.app.preferences.ribbon_tabs_only = saved_folded;
            ipad.rectangle();
            ipad.h.app.run("sketch.finish", json!({})).unwrap();
            ipad.frames(5);
            let before = ipad.h.app.session.doc.to_json();
            let ribbon_height = rect_of("toolbar").unwrap().height();
            ipad.h.app.start("solid.extrude");
            ipad.h.settle();
            ipad.frames(5);
            assert!(ipad.h.app.dialog.is_some());
            ipad.bottom = 443.0;
            ipad.frames(5);
            let dialog = rect_of("dialog:outer").unwrap();
            let content = ipad.h.ctx.content_rect();
            let answers = ["ok", "cancel"].map(|action| {
                // Floating feature dialogs may cover the viewport pair. Their equivalent
                // pinned footer action must then remain visible above the keyboard.
                let corner = rect_of(&format!("view:confirm:{action}")).filter(|rect| content.contains_rect(*rect) && !dialog.intersects(*rect));
                if let Some(rect) = corner {
                    assert!(rect.width() >= 48.0 && rect.height() >= 48.0);
                    rect
                } else {
                    let footer = rect_of(&format!("dialog:{action}")).expect("the feature dialog has an answer");
                    assert!(
                        footer.is_positive() && content.contains_rect(footer) && dialog.contains(footer.center()),
                        "{action} is hidden: {footer:?}, dialog {dialog:?}, content {content:?}, saved folded {saved_folded}"
                    );
                    footer
                }
            });
            disjoint(&answers);
            assert_eq!(ipad.h.app.preferences.ribbon_tabs_only, saved_folded);
            ipad.tap_at(answers[usize::from(!commit)].center());
            ipad.h.settle();
            ipad.frames(5);
            assert!(ipad.h.app.dialog.is_none(), "the visible answer must complete the actual extrusion dialog");
            if commit {
                ipad.h.step(&json!({"expect":{"bodies":1}})).unwrap();
            } else {
                assert_eq!(ipad.h.app.session.doc.to_json(), before, "Cancel drops the extrusion preview");
            }
            ipad.bottom = 20.0;
            ipad.frames(5);
            assert_eq!(ipad.h.app.preferences.ribbon_tabs_only, saved_folded);
            assert_eq!(rect_of("toolbar").unwrap().height(), ribbon_height);
        }
    }

    #[test]
    fn folded_ribbon_keeps_its_tools_reachable_after_a_portrait_landscape_change() {
        for (width, height) in SIZES.into_iter().step_by(2) {
            let mut ipad = Ipad::new(width, height);
            ipad.h.app.preferences.ribbon_tabs_only = true;
            ipad.frames(5);
            ipad.tap("tab:MODEL");
            assert!(rect_of("ribbon:open").is_some());
            ipad.resize(height, width);
            let open = rect_of("ribbon:open").expect("rotation does not dismiss a ribbon opened by touch");
            let create = ipad.target("button:sketch.create");
            assert!(open.contains_rect(create), "Create Sketch is not clipped by the open ribbon");
            ipad.tap("button:sketch.create");
            assert!(ipad.h.app.dialog.is_some(), "the tool runs through the resized ribbon");
            assert!(rect_of("ribbon:open").is_none());
        }
    }

    #[test]
    fn settings_can_be_opened_from_the_workspace_and_home_with_german_labels() {
        for (width, height) in SIZES {
            let mut ipad = Ipad::new(width, height);
            for home in [false, true] {
                if home {
                    ipad.tap("tablet:header:home");
                    assert!(ipad.h.app.home.open);
                }
                ipad.tap("tablet:header:settings");
                assert!(ipad.h.app.prefs_window.shell.open);
                let preferences = ipad.h.ctx.memory(|memory| memory.area_rect(egui::Id::unique("sc_prefs"))).unwrap();
                assert!(ipad.h.ctx.content_rect().contains_rect(preferences), "German settings are clipped at {width} x {height}: {preferences:?}");
                ipad.h.app.prefs_window.shell.open = false;
                ipad.frames(4);
            }
        }
    }

    #[test]
    fn fit_navigation_remains_operable_after_repeated_safe_area_and_size_changes() {
        let mut ipad = Ipad::new(SIZES[0].0, SIZES[0].1);
        ipad.h.app.run("solid.box", json!({"length":40, "width":30, "height":20, "corner":[100,20,0]})).unwrap();
        let document = ipad.h.app.session.doc.to_json();
        for (index, (width, height)) in SIZES.into_iter().enumerate() {
            ipad.bottom = if index % 2 == 0 { 20.0 } else { 300.0 };
            ipad.resize(width, height);
            ipad.h.app.cam_anim = None;
            ipad.h.app.cam.distance = 10000.0;
            ipad.frames(3);
            ipad.tap("nav:slot:fit");
            ipad.frames(40);
            assert!(ipad.h.app.cam.distance < 1000.0, "Fit must still act on the model at {width} x {height}");
            assert_eq!(ipad.h.app.session.doc.to_json(), document, "navigation must not edit the document");
            let nav = ["fit", "home", "selection_mode", "visual_style", "display"].map(|id| ipad.target(&format!("nav:slot:{id}")));
            disjoint(&nav);
        }
    }
}
