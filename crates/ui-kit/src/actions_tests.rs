use crate::test_support::*;
use crate::*;

use egui::Ui;
use solidcraft_ui_registry as registry;

#[test]
fn footer_left_icon_label_truncates_without_overlapping_the_normal_pair() {
    for width in [480.0, 240.0, 180.0] {
        let ctx = context();
        ctx.enable_accesskit();
        let label = "Start another bead with the current settings";
        let clicked = std::cell::Cell::new(false);
        let action = std::cell::Cell::new(Action::None);
        let run = |events| {
            raw_frame(&ctx, egui::RawInput { events, focused: true, ..Default::default() }, |ui| {
                ui.set_width(width);
                scope(ui, |ui| {
                    action.set(footer_with_left(ui, "OK", "Cancel", true, Footer::default(), |ui| {
                        let response = icon_label_button(ui, label, "plus", true, false);
                        registry::publish_target("test:left", response.rect);
                        clicked.set(response.clicked());
                    }));
                });
            })
        };
        run(vec![]);
        let output = run(vec![]);
        let band = registry::rect_of("dialog:footer").unwrap();
        let left = registry::rect_of("test:left").unwrap();
        let cancel = registry::rect_of("dialog:cancel").unwrap();
        let ok = registry::rect_of("dialog:ok").unwrap();
        assert!(band.contains_rect(left) && band.contains_rect(cancel) && band.contains_rect(ok), "width {width}");
        assert_eq!(left.left(), band.left() + solidcraft_theme::Tokens::get().space_12);
        assert!(left.right() <= cancel.left() && cancel.right() <= ok.left(), "width {width}: {left:?}, {cancel:?}, {ok:?}");
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.rect == left && rect.stroke.width > 0.0)));
        let update = output.platform_output.accesskit_update.as_ref().unwrap();
        assert!(update.nodes.iter().any(|(_, node)| node.label() == Some(label) && node.role() == egui::accesskit::Role::Button));
        if width == 480.0 {
            assert!(text_shapes(&output).any(|text| text.galley.job.text == label && !text.galley.elided));
        } else if width == 240.0 {
            assert!(text_shapes(&output).any(|text| text.galley.job.text == label && text.galley.elided));
        }
        run(pointer(left.center(), true));
        run(pointer(left.center(), false));
        assert!(clicked.get(), "width {width}: left action works");
        assert_eq!(action.get(), Action::None, "the caller owns the left action");
        run(pointer(cancel.center(), true));
        run(pointer(cancel.center(), false));
        assert_eq!(action.get(), Action::Cancel);
        run(pointer(ok.center(), true));
        run(pointer(ok.center(), false));
        assert_eq!(action.get(), Action::Ok);
    }
}

#[test]
fn footer_clicks_and_keyboard_respect_validation_and_editor_focus() {
    for enabled in [false, true] {
        let ctx = crate::test_support::context();
        let mut action = Action::None;
        let mut draw = |ui: &mut Ui| {
            action = footer(ui, "OK", "Cancel", enabled, Footer::default());
        };
        frame(&ctx, vec![], &mut draw);
        let pos = registry::handle_at("dialog:ok").unwrap();
        frame(&ctx, pointer(pos, true), &mut draw);
        frame(&ctx, pointer(pos, false), &mut draw);
        assert_eq!(action, if enabled { Action::Ok } else { Action::None });
        // Button clicks may own focus; keyboard submission is for an unfocused form.
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        frame(&ctx, key(egui::Key::Enter), |ui| action = footer(ui, "OK", "Cancel", enabled, Footer::default()));
        assert_eq!(action, if enabled { Action::Ok } else { Action::None });
        frame(&ctx, key(egui::Key::Escape), |ui| action = footer(ui, "OK", "Cancel", enabled, Footer::default()));
        assert_eq!(action, Action::Cancel);
        frame(&ctx, vec![], |ui| {
            footer(ui, "OK", "Cancel", enabled, Footer::default());
        });
        let cancel = registry::handle_at("dialog:cancel").unwrap();
        frame(&ctx, pointer(cancel, true), |ui| action = footer(ui, "OK", "Cancel", enabled, Footer::default()));
        frame(&ctx, pointer(cancel, false), |ui| action = footer(ui, "OK", "Cancel", enabled, Footer::default()));
        assert_eq!(action, Action::Cancel);
    }
    let ctx = crate::test_support::context();
    let mut action = Action::None;
    let mut text = "radius".to_string();
    frame(&ctx, vec![], |ui| {
        let response = ui.text_edit_singleline(&mut text);
        response.request_focus();
        footer(ui, "OK", "Cancel", true, Footer::default());
    });
    frame(&ctx, key(egui::Key::Enter), |ui| {
        ui.text_edit_singleline(&mut text).request_focus();
        action = footer(ui, "OK", "Cancel", true, Footer::default());
    });
    // A text editor handles Enter itself; the footer cannot apply merely because it was pressed.
    assert_eq!(action, Action::None);
}

/// #33830: a click on a row icon does the action and leaves the keyboard free, so the
/// next shortcut is not swallowed as typing.
#[test]
fn clicking_an_icon_button_leaves_the_keyboard_free() {
    let ctx = crate::test_support::context();
    let mut text = "note".to_string();
    let clicked = std::cell::Cell::new(false);
    let rect = egui::Rect::from_min_size(egui::pos2(240.0, 80.0), egui::vec2(24.0, 24.0));
    frame(&ctx, vec![], |ui| {
        ui.text_edit_singleline(&mut text).request_focus();
        quiet_icon_button_at(ui, rect, "select", "Select");
    });
    assert!(ctx.memory(|memory| memory.focused().is_some()), "the text box starts with the keyboard");
    frame(&ctx, pointer(rect.center(), true), |ui| {
        ui.text_edit_singleline(&mut text);
        quiet_icon_button_at(ui, rect, "select", "Select");
    });
    frame(&ctx, pointer(rect.center(), false), |ui| {
        ui.text_edit_singleline(&mut text);
        clicked.set(quiet_icon_button_at(ui, rect, "select", "Select").clicked());
    });
    assert!(clicked.get(), "the icon still clicks");
    assert!(ctx.memory(|memory| memory.focused().is_none()), "the icon does not keep the keyboard");
}

/// Enter on an icon that already has the keyboard activates it and stays there, so Tab
/// continues from that icon (#33830 review).
#[test]
fn enter_on_a_focused_icon_keeps_the_keyboard() {
    let ctx = crate::test_support::context();
    let rect = egui::Rect::from_min_size(egui::pos2(240.0, 80.0), egui::vec2(24.0, 24.0));
    let id = std::cell::Cell::new(None);
    frame(&ctx, vec![], |ui| {
        id.set(Some(quiet_icon_button_at(ui, rect, "select", "Select").id));
    });
    let icon = id.get().expect("the icon was drawn");
    ctx.memory_mut(|memory| memory.request_focus(icon));
    let clicked = std::cell::Cell::new(false);
    frame(&ctx, key(egui::Key::Enter), |ui| {
        clicked.set(quiet_icon_button_at(ui, rect, "select", "Select").clicked());
    });
    assert!(clicked.get(), "Enter activates the focused icon");
    assert!(ctx.memory(|memory| memory.has_focus(icon)), "Enter leaves the keyboard on the icon");
}

#[test]
fn enabled_buttons_show_the_pointing_hand_and_disabled_ones_do_not() {
    for (enabled, expected) in [(true, egui::CursorIcon::PointingHand), (false, egui::CursorIcon::Default)] {
        let ctx = crate::test_support::context();
        let mut draw = |ui: &mut Ui| {
            footer(ui, "OK", "Cancel", enabled, Footer { apply: Some("Apply"), ..Default::default() });
        };
        frame(&ctx, vec![], &mut draw);
        let ok = registry::handle_at("dialog:ok").unwrap();
        // Settled over two frames: the hover is known from the first frame's layout.
        frame_cursor(&ctx, ok, &mut draw);
        assert_eq!(frame_cursor(&ctx, ok, &mut draw), expected, "OK, enabled {enabled}");
        // Apply is a button too, and Cancel is always enabled.
        let apply = registry::handle_at("dialog:apply").unwrap();
        frame_cursor(&ctx, apply, &mut draw);
        assert_eq!(frame_cursor(&ctx, apply, &mut draw), expected, "Apply, enabled {enabled}");
        let cancel = registry::handle_at("dialog:cancel").unwrap();
        frame_cursor(&ctx, cancel, &mut draw);
        assert_eq!(frame_cursor(&ctx, cancel, &mut draw), egui::CursorIcon::PointingHand, "Cancel is always enabled");
    }
}

#[test]
fn bounded_text_button_is_plain_truncates_and_keeps_its_full_accessible_name() {
    let label = "A design with a very long name that cannot fit in its row";
    for enabled in [false, true] {
        let ctx = crate::test_support::context();
        ctx.enable_accesskit();
        let response = std::cell::RefCell::new(None);
        let run = |events: Vec<egui::Event>| {
            raw_frame(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 300.0))),
                    events,
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    scope(ui, |ui| {
                        *response.borrow_mut() = Some(text_button_bounded(ui, label, enabled, 120.0));
                    });
                },
            )
        };
        let output = run(vec![]);
        let rect = response.borrow().as_ref().unwrap().rect;
        assert!(rect.width() <= 120.0, "the name stays inside its column");
        assert!((rect.height() - solidcraft_theme::Tokens::get().control_height).abs() < 1.0, "the name shares the row's control height");
        let tree = output.platform_output.accesskit_update.as_ref().unwrap();
        let node = tree.nodes.iter().find(|(_, node)| node.role() == egui::accesskit::Role::Button && node.label() == Some(label)).unwrap();
        assert_eq!(node.1.is_disabled(), !enabled);
        let mut elided = false;
        let mut idle_frame = false;
        for clipped in &output.shapes {
            each_shape(&clipped.shape, &mut |shape| match shape {
                egui::Shape::Text(text) => elided |= text.galley.elided,
                egui::Shape::Rect(shape) if shape.rect == rect => {
                    idle_frame |= shape.stroke.width > 0.0 || shape.fill != egui::Color32::TRANSPARENT;
                }
                _ => {}
            });
        }
        assert!(elided, "a long name is truncated");
        assert!(!idle_frame, "a name has no idle button border or fill");
        run(vec![egui::Event::PointerMoved(rect.center())]);
        let hover = run(vec![egui::Event::PointerMoved(rect.center())]);
        assert_eq!(hover.platform_output.cursor_icon, if enabled { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Default });
        run(pointer(rect.center(), true));
        run(pointer(rect.center(), false));
        assert_eq!(response.borrow().as_ref().unwrap().clicked(), enabled);
        assert!(!response.borrow().as_ref().unwrap().has_focus(), "pointer clicks leave no focus ring");
        run(vec![egui::Event::PointerGone]);
        run(key(egui::Key::Tab));
        assert_eq!(response.borrow().as_ref().unwrap().has_focus(), enabled, "keyboard focus remains available");
    }
}

#[test]
fn bounded_text_button_aligns_short_and_long_names_with_the_column_start() {
    let ctx = crate::test_support::context();
    let names = ["Bracket", "A design with a very long name that cannot fit in its row"];
    let mut rows = Vec::new();
    let output = raw_frame(
        &ctx,
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 300.0))), ..Default::default() },
        |ui| {
            scope(ui, |ui| {
                for name in names {
                    let response = text_button_bounded(ui, name, true, 120.0);
                    rows.push((name, response.rect));
                }
            });
        },
    );
    for (name, rect) in rows {
        assert!((rect.width() - 120.0).abs() < 1.0, "the name keeps the full column width");
        let mut text_left = None;
        for clipped in &output.shapes {
            each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Text(text) = shape
                    && text.galley.job.text == name
                {
                    text_left = Some(text.pos.x);
                }
            });
        }
        assert!((text_left.unwrap() - rect.left()).abs() < 1.0, "{name}: names start at the same left edge as their paths");
    }
}

/// With nothing to apply (#8561), Apply is disabled for the pointer, the keyboard and
/// accessibility, and drawn with the theme's dim ink; with a change it works as before. OK and
/// Cancel are not affected. The same holds for a confirmation's third action on the left.
#[test]
fn apply_with_nothing_to_apply_is_disabled_for_pointer_keyboard_and_accessibility() {
    use solidcraft_theme::Tokens;
    for confirm in [false, true] {
        for nothing_to_apply in [true, false] {
            let live = !nothing_to_apply;
            let ctx = crate::test_support::context();
            ctx.enable_accesskit();
            let action = std::cell::Cell::new(Action::None);
            let run = |events: Vec<egui::Event>| {
                registry::clear_handles();
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 400.0))),
                    events,
                    focused: true,
                    ..Default::default()
                };
                crate::test_support::raw_frame(&ctx, input, |ui| {
                    ui.set_width(280.0);
                    scope(ui, |ui| {
                        let options = Footer { apply: Some("Apply"), confirm, nothing_to_apply, ..Default::default() };
                        action.set(footer(ui, "OK", "Cancel", true, options));
                    });
                })
            };
            let case = format!("confirm {confirm}, nothing to apply {nothing_to_apply}");
            let output = run(vec![]);
            assert_eq!(registry::count_of("dialog:apply:enabled"), Some(f64::from(live)), "{case}");
            assert_eq!(registry::count_of("dialog:ok:enabled"), Some(1.0), "{case}: OK keeps its own state");
            let node = output
                .platform_output
                .accesskit_update
                .as_ref()
                .and_then(|update| update.nodes.iter().find(|(_, node)| node.label() == Some("Apply")))
                .map(|(_, node)| node.clone())
                .unwrap_or_else(|| panic!("{case}: Apply is an accessible button"));
            assert_eq!(node.role(), egui::accesskit::Role::Button, "{case}");
            assert_eq!(node.is_disabled(), nothing_to_apply, "{case}: accessibility reports the state");
            if !confirm {
                let ink = crate::test_support::text_shapes(&output)
                    .find(|text| text.galley.job.text == "Apply")
                    .and_then(|text| text.galley.job.sections.first().map(|section| section.format.color))
                    .unwrap_or_else(|| panic!("{case}: Apply's label is painted"));
                let t = Tokens::get();
                assert_eq!(ink, if live { t.form_ink } else { t.form_dim }, "{case}: a disabled Apply looks disabled");
            }

            // The pointer: no hand and no click without something to apply.
            let apply = registry::handle_at("dialog:apply").unwrap_or_else(|| panic!("{case}: Apply has a handle"));
            run(vec![egui::Event::PointerMoved(apply)]);
            let cursor = run(vec![egui::Event::PointerMoved(apply)]).platform_output.cursor_icon;
            assert_eq!(cursor, if live { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Default }, "{case}");
            run(pointer(apply, true));
            run(pointer(apply, false));
            assert_eq!(action.get(), if live { Action::Apply } else { Action::None }, "{case}: click");

            // The keyboard: Tab never lands on a disabled Apply, so Space/Enter can't press it.
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
            let mut focused = Vec::new();
            for _ in 0..4 {
                for event in run(key(egui::Key::Tab)).platform_output.events {
                    if let egui::output::OutputEvent::FocusGained(info) = event {
                        focused.push(info.label.unwrap_or_default());
                    }
                }
            }
            assert!(focused.iter().any(|label| label == "Cancel"), "{case}: Tab reaches the footer: {focused:?}");
            assert_eq!(focused.iter().any(|label| label == "Apply"), live, "{case}: Tab and Apply: {focused:?}");
        }
    }
}

#[test]
fn positioned_shared_buttons_center_text_and_respect_disabled_clicks_in_both_themes() {
    use egui::{Pos2, RawInput, Rect, RichText, Shape, vec2};
    use solidcraft_theme::Tokens;
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        for enabled in [false, true] {
            let ctx = crate::test_support::context();
            solidcraft_theme::apply(&ctx);
            let rects =
                [Rect::from_min_size(egui::pos2(20.0, 30.0), vec2(108.0, 32.0)), Rect::from_min_size(egui::pos2(140.0, 30.0), vec2(108.0, 32.0))];
            let mut clicks = [0_usize; 2];
            let mut draw = |events| {
                let mut output = ctx.run_ui(
                    RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320.0, 200.0))), events, focused: true, ..Default::default() },
                    |ui| {
                        ui.add_enabled_ui(enabled, |ui| {
                            for (index, (label, variant)) in [("Recover", Button::Primary), ("Discard", Button::Normal)].into_iter().enumerate() {
                                let response = button_at(
                                    ui,
                                    label,
                                    rects[index],
                                    RichText::new(label).font(crate::type_face::semibold(Tokens::get().font_button)),
                                    variant,
                                );
                                assert_eq!(response.rect, rects[index]);
                                assert_eq!(response.enabled(), enabled);
                                if response.clicked() {
                                    clicks[index] += 1;
                                }
                            }
                        });
                    },
                );
                output.textures_delta.clear();
                output
            };
            let output = draw(vec![]);
            for (index, label) in ["Recover", "Discard"].into_iter().enumerate() {
                let text = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        Shape::Text(text) if text.galley.job.text == label => Some(text),
                        _ => None,
                    })
                    .expect("native button label is painted");
                if enabled && index == 0 {
                    let ink = text.galley.job.sections.first().expect("primary text format").format.color;
                    let fill = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            Shape::Rect(rect) if rect.rect.intersects(rects[0]) && rect.fill.a() == 255 => Some(rect.fill),
                            _ => None,
                        })
                        .expect("primary button fill is painted");
                    assert!(solidcraft_theme::contrast_ratio(ink, fill) >= 4.5, "primary label remains legible in both themes");
                    // The built-in themes keep their white ink on the accent; Dark's blue deepens for it.
                    assert_eq!(ink, Tokens::get().on_accent, "dark={dark}: primary label keeps the theme's on-accent ink");
                }
                let center = text.pos + text.galley.size() / 2.0;
                assert!((center.x - rects[index].center().x).abs() <= 1.0, "{label} horizontal center: {center:?}");
                assert!((center.y - rects[index].center().y).abs() <= 1.0, "{label} vertical center: {center:?}");
            }
            for rect in rects {
                draw(pointer(rect.center(), true));
                draw(pointer(rect.center(), false));
            }
            assert_eq!(clicks, if enabled { [1, 1] } else { [0, 0] });
        }
    }
    solidcraft_theme::set_dark(previous);
}

/// Regression for #35481: a placing tool card with Apply and Finish (no OK label) must enable
/// Apply whenever `valid` is true (unless `nothing_to_apply`), in both the bottom footer and the
/// top header bar, while keeping `dialog:ok:enabled` false and Enter non-submitting.
#[test]
fn apply_without_ok_button_follows_valid_in_footer_and_header() {
    for (valid, nothing_to_apply) in [(false, false), (true, false), (true, true)] {
        let expect_apply = valid && !nothing_to_apply;
        let ctx = crate::test_support::context();
        let action = std::cell::Cell::new(Action::None);
        let run = |events: Vec<egui::Event>| {
            registry::clear_handles();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 200.0))),
                events,
                focused: true,
                ..Default::default()
            };
            crate::test_support::raw_frame(&ctx, input, |ui| {
                ui.set_width(280.0);
                scope(ui, |ui| {
                    let options = Footer { apply: Some("Apply"), nothing_to_apply, ..Default::default() };
                    action.set(footer(ui, "", "Finish", valid, options));
                });
            })
        };
        let case = format!("footer valid={valid} nothing_to_apply={nothing_to_apply}");
        run(vec![]);
        assert_eq!(registry::count_of("dialog:ok:enabled"), Some(0.0), "{case}: no OK button");
        assert_eq!(registry::count_of("dialog:apply:enabled"), Some(f64::from(expect_apply)), "{case}");
        let apply = registry::handle_at("dialog:apply").unwrap_or_else(|| panic!("{case}: Apply handle"));
        run(vec![egui::Event::PointerMoved(apply)]);
        let cursor = run(vec![egui::Event::PointerMoved(apply)]).platform_output.cursor_icon;
        assert_eq!(cursor, if expect_apply { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Default }, "{case}");
        run(pointer(apply, true));
        run(pointer(apply, false));
        assert_eq!(action.get(), if expect_apply { Action::Apply } else { Action::None }, "{case}: click");
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        run(key(egui::Key::Enter));
        assert_eq!(action.get(), Action::None, "{case}: Enter does not emit Ok without an OK button");
    }

    for valid in [false, true] {
        let ctx = crate::test_support::context();
        let action = std::cell::Cell::new(Action::None);
        let run = |events: Vec<egui::Event>| {
            registry::clear_handles();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 200.0))),
                events,
                focused: true,
                ..Default::default()
            };
            crate::test_support::raw_frame(&ctx, input, |ui| {
                ui.set_width(280.0);
                scope(ui, |ui| {
                    let (band, _) = ui.allocate_exact_size(egui::vec2(280.0, 32.0), egui::Sense::hover());
                    let header = HeaderActions::new(ui, band, band.right(), "", Some("Apply"), "Finish");
                    action.set(header.show(ui, valid));
                });
            })
        };
        let case = format!("header valid={valid}");
        run(vec![]);
        assert_eq!(registry::count_of("dialog:ok:enabled"), Some(0.0), "{case}: no OK button");
        assert_eq!(registry::count_of("dialog:apply:enabled"), Some(f64::from(valid)), "{case}");
        let apply = registry::handle_at("dialog:apply").unwrap_or_else(|| panic!("{case}: Apply handle"));
        run(pointer(apply, true));
        run(pointer(apply, false));
        assert_eq!(action.get(), if valid { Action::Apply } else { Action::None }, "{case}: click");
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        run(key(egui::Key::Enter));
        assert_eq!(action.get(), Action::None, "{case}: Enter does not emit Ok without an OK button");
    }
}

#[test]
fn icon_toggle_paints_and_reports_its_on_state() {
    let t = solidcraft_theme::Tokens::get();
    let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(32.0, 32.0));
    for on in [false, true] {
        let ctx = context();
        ctx.enable_accesskit();
        let clicked = std::cell::Cell::new(false);
        let run = |events| {
            raw_frame(&ctx, egui::RawInput { events, focused: true, ..Default::default() }, |ui| {
                clicked.set(icon_toggle_at(ui, rect, "close", "Show the Browser", on).clicked());
            })
        };
        run(vec![]);
        let output = run(vec![]);
        let lit = output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Rect(r) if r.rect == rect && r.fill == t.selected_bg));
        assert_eq!(lit, on, "on {on}: the selected fill shows exactly while on");
        let update = output.platform_output.accesskit_update.as_ref().unwrap();
        let node = update
            .nodes
            .iter()
            .map(|(_, node)| node)
            .find(|node| node.label() == Some("Show the Browser"))
            .expect("the toggle is in the accessibility tree");
        assert_eq!(node.role(), egui::accesskit::Role::Button);
        let toggled = if on { egui::accesskit::Toggled::True } else { egui::accesskit::Toggled::False };
        assert_eq!(node.toggled(), Some(toggled), "on {on}: it reports its state");
        run(pointer(rect.center(), true));
        run(pointer(rect.center(), false));
        assert!(clicked.get(), "on {on}: a click reaches the caller");
    }
}

/// #41358: Tab shows which button it reached, also on the buttons that paint their own frame: an
/// outline inside the button, in a colour that reads on it, and nothing else changes.
#[test]
fn buttons_that_paint_their_own_frame_show_the_keyboard_focus() {
    use solidcraft_theme::Tokens;
    type Draw = fn(&mut Ui) -> egui::Response;
    let variants: [(&str, bool, Draw); 7] = [
        ("icon and label", false, |ui| icon_label_button(ui, "Rebuild All", "select", true, false)),
        ("danger", false, |ui| icon_label_button(ui, "Remove", "close", true, true)),
        ("primary", true, |ui| icon_label_action(ui, "Import", Some("select"), true, true)),
        ("compact with label", false, |ui| compact_icon_label_button(ui, "Paint", "appearance", true)),
        ("icon alone", false, |ui| icon_action(ui, "Remove", "close", true, false)),
        ("compact", false, |ui| compact_button(ui, "…", "More", true, false)),
        ("compact toggle", false, |ui| compact_toggle(ui, "★", "Favorite", true, false)),
    ];
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        let t = Tokens::get();
        for (name, filled, draw) in variants {
            let ctx = context();
            solidcraft_theme::apply(&ctx);
            let button = std::cell::Cell::new(egui::Rect::NOTHING);
            let focused = std::cell::Cell::new(false);
            // The outlines without a fill inside the button, and how many shapes were painted.
            let run = |events| {
                let output = raw_frame(&ctx, egui::RawInput { events, focused: true, ..Default::default() }, |ui| {
                    let response = draw(ui);
                    button.set(response.rect);
                    focused.set(response.has_focus());
                });
                let outlines: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Rect(r) if r.fill == egui::Color32::TRANSPARENT && !r.stroke.is_empty() => Some((r.rect, r.stroke.color)),
                        _ => None,
                    })
                    .collect();
                (outlines, output.shapes.len())
            };
            run(vec![]);
            let (outlines, count) = run(vec![]);
            assert!(outlines.is_empty() && !focused.get(), "{name}, dark {dark}: no outline without the focus");
            let size = button.get();
            run(key(egui::Key::Tab));
            let (outlines, with_focus) = run(vec![]);
            assert!(focused.get(), "{name}, dark {dark}: Tab reaches it");
            assert_eq!(button.get(), size, "{name}, dark {dark}: it keeps its size");
            assert_eq!(with_focus, count + 1, "{name}, dark {dark}: only the outline is added");
            let [(outline, color)] = outlines[..] else { panic!("{name}, dark {dark}: one outline: {outlines:?}") };
            assert!(size.contains_rect(outline), "{name}, dark {dark}: the outline stays inside the button");
            let fill = if filled { t.form_primary } else { t.control_fill };
            let contrast = solidcraft_theme::contrast_ratio(color, fill);
            assert!(contrast >= 3.0, "{name}, dark {dark}: the outline reads on the button: {contrast}");
        }
    }
    solidcraft_theme::set_dark(previous);
}
