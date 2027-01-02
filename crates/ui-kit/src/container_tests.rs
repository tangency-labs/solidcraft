use super::*;
use egui::Ui;

fn raw_input() -> egui::RawInput {
    egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 400.0))), focused: true, ..Default::default() }
}

/// A secondary window drawn in the main window's pass before the main window's modal card ("Save
/// changes?") is held by the card that pass's predecessor showed, as one drawn after it is by
/// this pass's: the order of the two in the main window's pass does not free the keyboard
/// (#34244 review).
#[test]
fn a_window_drawn_before_the_main_windows_modal_card_is_held_by_it() {
    egui::Context::set_immediate_viewport_renderer(|ctx, viewport| {
        let mut raw = raw_input();
        raw.viewport_id = viewport.ids.this;
        raw.viewports.insert(viewport.ids.this, egui::ViewportInfo::default());
        let mut draw = viewport.viewport_ui_cb;
        let mut out = ctx.run_ui(raw, |ui| draw(ui));
        out.textures_delta.clear();
    });
    let ctx = crate::test_support::context();
    ctx.set_embed_viewports(false);
    let window = egui::ViewportId::from_hash_of("dialog window");
    let mut held = Vec::new();
    for _ in 0..3 {
        let mut out = ctx.run_ui(raw_input(), |ui| {
            let ctx = ui.ctx().clone();
            ctx.show_viewport_immediate(window, egui::ViewportBuilder::default(), |ui, _| {
                held.push(Container::modal_input_blocked_here_or_root(ui.ctx()));
            });
            Container::new(&ctx, Surface::Window).modal(Id::unique("save changes")).show(&ctx, |ui| ui.label("Save changes?"));
        });
        out.textures_delta.clear();
    }
    assert_eq!(held, [false, true, true], "no card before the first pass; the card holds the window after it");
}

/// A caller converted from egui's `on_hover_text` keeps what that gave screen readers: the
/// tip is the widget's description, and its name when it had none. A label is named by its
/// text (its accesskit value), so it only gains the description.
#[test]
fn backing_hover_text_describes_the_widget_for_accessibility() {
    let ctx = crate::test_support::context();
    ctx.enable_accesskit();
    let mut keep = false;
    let mut open = false;
    let mut draw = |ui: &mut Ui| {
        crate::checkbox(ui, "Keep", &mut keep).backing_on_hover_text("Keeps the file");
        crate::checkbox(ui, "Open", &mut open).backing_on_hover_text_at_pointer("Opens it");
        ui.label("Note").backing_on_hover_text("A note");
    };
    crate::test_support::raw_frame(&ctx, raw_input(), &mut draw);
    let out = crate::test_support::raw_frame(&ctx, raw_input(), &mut draw);
    let tree = out.platform_output.accesskit_update.expect("accesskit is on");
    // A checkbox is named by its label, a label by its value (its text run is a child node).
    let described = |role: egui::accesskit::Role, name: &str| {
        tree.nodes
            .iter()
            .find(|(_, n)| n.role() == role && (n.label() == Some(name) || n.value() == Some(name)))
            .map(|(_, n)| n.description().map(str::to_owned))
    };
    assert_eq!(described(egui::accesskit::Role::CheckBox, "Keep"), Some(Some("Keeps the file".into())));
    assert_eq!(described(egui::accesskit::Role::CheckBox, "Open"), Some(Some("Opens it".into())));
    assert_eq!(described(egui::accesskit::Role::Label, "Note"), Some(Some("A note".into())));
}

/// A surface that is translucent only to be seen through (or because a host fades it) is not a
/// glass material: it asks for no blurred backdrop, while an ordinary adaptive card still does.
/// Needs no GPU: it checks the decision, and the marker count of a blur-less frame stays zero.
#[test]
fn a_see_through_container_never_blurs_but_a_glass_card_does() {
    let glass = Container::for_layout(LayoutMode::Floating, Surface::Panel);
    assert!(glass.blurs());
    assert!(!glass.see_through().blurs());
    assert!(!Container::for_layout(LayoutMode::Floating, Surface::Canvas).blurs(), "only adaptive surfaces are glass");
    // The decision does not leak: `see_through` is a per-value flag, not a global switch.
    assert!(glass.blurs());

    let fill = Color32::from_rgba_unmultiplied(40, 80, 100, 180);
    let frame = Frame::NONE.fill(fill);
    let ctx = crate::test_support::context();
    // No active blur scope: no backdrop is requested for either, and nothing is emitted.
    assert!(glass.background(&ctx, frame).is_none());
    assert!(glass.see_through().background(&ctx, frame).is_none());
    // Glass material at full opacity wants the backdrop; faded, opaque or empty fills do not.
    assert!(crate::blur::wants_backdrop(fill, 1.0, true) || !cfg!(not(target_arch = "wasm32")));
    assert!(!crate::blur::wants_backdrop(fill, 0.99, true));
    assert!(!crate::blur::wants_backdrop(fill, 0.0, true));
    assert!(!crate::blur::wants_backdrop(fill, f32::NAN, true));
    assert!(!crate::blur::wants_backdrop(fill, 1.0, false));
    assert!(!crate::blur::wants_backdrop(Color32::from_rgb(40, 80, 100), 1.0, true));
    assert!(!crate::blur::wants_backdrop(Color32::TRANSPARENT, 1.0, true));
}

/// Backdrop decoration must not replay the click that gave a sketch field focus.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn blurred_backdrop_keeps_focus_requested_during_a_viewport_click() {
    let ctx = crate::test_support::context();
    let id = egui::Id::unique("dimension_focus");
    let mut text = String::new();
    let pointer = egui::pos2(280.0, 350.0);
    for pressed in [None, Some(true), Some(false)] {
        let mut input = raw_input();
        input.events.push(egui::Event::PointerMoved(pointer));
        if let Some(pressed) = pressed {
            input.events.push(egui::Event::PointerButton {
                pos: pointer,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        crate::test_support::raw_frame(&ctx, input, |ui| {
            let response = ui.add(egui::TextEdit::singleline(&mut text).id(id));
            if pressed == Some(false) {
                assert!(ui.input(|input| input.pointer.any_click()));
                response.request_focus();
                assert_eq!(ctx.memory(|memory| memory.focused()), Some(id));
                let state = crate::blur::panel_state(ui.painter(), response.rect.expand(5.0));
                assert_eq!(state[1], 1.0, "the backdrop contains the focused field");
                assert_eq!(ctx.memory(|memory| memory.focused()), Some(id), "decoration must preserve focus");
                let outside = egui::Rect::from_min_size(pointer, egui::vec2(10.0, 10.0));
                assert_eq!(crate::blur::panel_state(ui.painter(), outside)[1], 0.0);
                assert_eq!(ctx.memory(|memory| memory.focused()), Some(id));
            }
        });
    }
    let mut input = raw_input();
    input.events.push(egui::Event::Text("37".into()));
    crate::test_support::raw_frame(&ctx, input, |ui| {
        ui.add(egui::TextEdit::singleline(&mut text).id(id));
    });
    assert_eq!(text, "37", "typing after the click reaches the dimension field");
}

#[test]
fn long_toolbar_tooltip_keeps_native_placement_below_button() {
    long_help_with_room_below(false);
}

#[test]
fn long_dialog_help_with_room_below_keeps_native_placement() {
    long_help_with_room_below(true);
}

fn long_help_with_room_below(dialog: bool) {
    let ctx = crate::test_support::context();
    ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    let help = "This is a long description of a control with enough room underneath it. The help should continue to open below the control when it does not reach the dialog actions. We preserve the usual placement for this ordinary case.";
    let mut button = egui::Rect::NOTHING;
    let mut painted = None;
    for frame in 0..8 {
        let mut input = raw_input();
        input.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0)));
        input.time = Some(frame as f64);
        if frame > 1 {
            input.events.push(egui::Event::PointerMoved(button.center()));
        }
        let output = crate::test_support::raw_frame(&ctx, input, |ui| {
            if dialog {
                crate::Window::new(ui.scope_id().with("help_dialog"), "settings", "Options").show(ui.ctx(), true, |ui| {
                    crate::row(ui, "Field", |ui| {
                        let response = ui.button("Control");
                        button = response.rect;
                        response.backing_on_hover_help(help);
                    });
                    ui.add_space(200.0);
                });
            } else {
                let response = ui.button("Control");
                button = response.rect;
                response.backing_on_hover_text(help);
            }
        });
        for text in crate::test_support::text_shapes(&output) {
            if text.galley.text() == help {
                painted = Some(egui::Rect::from_min_size(text.pos, text.galley.size()));
            }
        }
    }
    let painted = painted.expect("long tooltip is painted");
    assert!(painted.top() >= button.bottom(), "help {painted:?} stays below {button:?}");
}
