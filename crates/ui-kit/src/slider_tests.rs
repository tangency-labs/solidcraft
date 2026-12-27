use super::*;
use egui::{Rect, Ui, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_registry as registry;

#[test]
fn blur_meter_boundaries_and_off_thumb() {
    for (radius, bars) in [(0.0, 0), (1.0, 1), (8.0, 1), (9.0, 2), (18.0, 3), (33.0, 5), (40.0, 5), (60.0, 5)] {
        assert_eq!(blur_cost_bars(radius), bars, "{radius}");
    }
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        for radius in [0.0, 18.25, 40.0] {
            let ctx = crate::test_support::context();
            let t = Tokens::get();
            let mut value = radius;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                scope(ui, |ui| {
                    slider(ui, &mut value, 0.0..=40.0, Slider { step: Some(1.0), show_value: false, off_endpoint: true, ..Default::default() });
                });
            });
            out.textures_delta.clear();
            assert_eq!(value, radius, "drawing cannot round persisted fractional values");
            assert_eq!(out.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::Circle(_))).count(), 1, "off/solid thumb has no native duplicate");
            let hit = registry::rect_of("dialog:slider_track:").expect("blur slider track");
            assert_eq!(
                out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect.left() < hit.right())).count(),
                2,
                "off/solid track has no native rail or backing rectangle"
            );
            let thumb = out
                .shapes
                .iter()
                .rev()
                .find_map(|s| match &s.shape {
                    egui::Shape::Circle(c) if c.radius == t.space_8 => Some(c),
                    _ => None,
                })
                .unwrap();
            assert_eq!(thumb.fill, if radius == 0.0 { egui::Color32::TRANSPARENT } else { t.form_primary });
            assert_eq!(thumb.stroke.color, if radius == 0.0 { t.form_dim } else { t.form_primary });
        }
    }
}

#[test]
fn every_slider_option_uses_the_same_token_thumb_in_both_themes() {
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        for (show_value, integer, enabled) in [(true, false, true), (true, false, false), (false, true, true)] {
            for formatted in [false, true] {
                let ctx = crate::test_support::context();
                let t = Tokens::get();
                let mut value: f64 = 1.0;
                let mut output = ctx.run_ui(
                    egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 200.0))), ..Default::default() },
                    |ui| {
                        scope(ui, |ui| {
                            ui.add_enabled_ui(enabled, |ui| {
                                slider(
                                    ui,
                                    &mut value,
                                    0.0..=2.0,
                                    Slider {
                                        step: formatted.then_some(0.05),
                                        format: if formatted { |v| format!("{:.0} %", v * 100.0) } else { |v| format!("{v:.2}") },
                                        show_value,
                                        integer,
                                        workspace_accent: false,
                                        off_endpoint: false,
                                        logarithmic: false,
                                    },
                                );
                            });
                        });
                    },
                );
                output.textures_delta.clear();
                let thumb = output
                    .shapes
                    .iter()
                    .rev()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Circle(c) if c.radius == t.space_8 => Some(c),
                        _ => None,
                    })
                    .expect("shared kit thumb");
                assert_eq!(thumb.stroke.width, t.space_2);
                // Disabled chrome uses egui's standard painter fade; geometry stays identical.
                if enabled {
                    assert_eq!(thumb.fill, t.control_fill);
                    assert_eq!(thumb.stroke.color, t.form_primary);
                }
                assert_eq!(value, 1.0);
            }
        }
    }
    solidcraft_theme::set_dark(previous);
}

#[test]
fn slider_steps_endpoints_disabled_input_and_hidden_editor_keep_native_behaviour() {
    for (show_value, integer, enabled) in [(true, false, true), (false, true, true), (true, false, false)] {
        let ctx = crate::test_support::context();
        let mut value: f64 = 1.0;
        let (min, max) = if integer { (0.0, 4.0) } else { (0.5, 2.5) };
        let track = std::cell::Cell::new(Rect::NOTHING);
        let mut draw = |ui: &mut Ui| {
            ui.add_enabled_ui(enabled, |ui| {
                let response = slider(ui, &mut value, min..=max, Slider { step: Some(0.05), show_value, integer, ..Default::default() });
                track.set(registry::rect_of("dialog:slider_track:").expect("slider track"));
                assert_eq!(response.rect.height(), Tokens::get().control_height);
            });
        };
        test_support::frame(&ctx, vec![], &mut draw);
        let hit = track.get();
        let at = pos2(hit.left() + hit.width() * 0.61, hit.center().y);
        test_support::frame(&ctx, test_support::pointer(at, true), &mut draw);
        test_support::frame(&ctx, test_support::pointer(at, false), &mut draw);
        if enabled {
            assert!(value > 1.0 && value < max);
            if integer {
                assert_eq!(value.fract(), 0.0);
            } else {
                assert!((value / 0.05 - (value / 0.05).round()).abs() < 1e-8);
            }
        } else {
            assert_eq!(value, 1.0);
        }
        // Rebuild the closure after inspecting the model, and reach both ends by pointer.
        for (at, expected) in [(hit.left_center(), min), (hit.right_center(), max)] {
            let mut draw = |ui: &mut Ui| {
                ui.add_enabled_ui(enabled, |ui| {
                    slider(ui, &mut value, min..=max, Slider { step: Some(0.05), show_value, integer, ..Default::default() });
                });
            };
            test_support::frame(&ctx, test_support::pointer(at, true), &mut draw);
            test_support::frame(&ctx, test_support::pointer(at, false), &mut draw);
            if enabled {
                assert!((value - expected).abs() < 1e-8);
            }
        }
    }
}

#[test]
fn continuous_slider_drawing_preserves_precision_and_all_scenario_aliases() {
    let ctx = crate::test_support::context();
    let mut value = 0.123456789;
    test_support::frame(&ctx, vec![], |ui| {
        row(ui, "Opacity", |ui| {
            slider(ui, &mut value, 0.0..=1.0, Default::default());
        });
    });
    assert_eq!(value, 0.123456789);
    let rect = registry::rect_of("dialog:slider:Opacity").expect("opacity slider rect");
    assert!(rect.contains(registry::handle_at("dialog:slider:Opacity").expect("opacity slider handle")));
    assert!(registry::rect_of("dialog:widget:Opacity").is_some());
}

#[test]
fn formatted_slider_editor_fits_without_shifting_the_track_during_a_scale_drag() {
    let ctx = crate::test_support::context();
    let mut widths = Vec::new();
    for mut value in [0.5, 1.0, 1.5, 2.5] {
        test_support::frame(&ctx, vec![], |ui| {
            let right = ui.available_rect_before_wrap().right();
            let response =
                slider(ui, &mut value, 0.5..=2.5, Slider { step: Some(0.05), format: |v| format!("{:.0} %", v * 100.0), ..Default::default() });
            assert!(response.rect.right() <= right, "formatted editor must fit: {:?} > {right}", response.rect);
            widths.push(registry::rect_of("dialog:slider_track:").expect("slider track").width());
        });
    }
    assert!(widths.windows(2).all(|pair| pair[0] == pair[1]), "dragging must not move the input range: {widths:?}");
}

/// The value box of a slider takes typed numbers (the per-axis speeds among them): Tab order reaches it
/// and Enter commits; a number past the range is held to the range.
#[test]
fn a_sliders_value_box_takes_typed_numbers_and_clamps_them_to_its_range() {
    use crate::test_support::*;
    for (typed, expected) in [("1.5", 1.5), ("9", 3.0), ("-4", 0.0), ("−4", 0.0), ("–4", 0.0), ("0", 0.0)] {
        let ctx = crate::test_support::context();
        let mut value = 1.0_f32;
        let mut draw = |ui: &mut Ui| {
            slider(ui, &mut value, 0.0..=3.0, Slider { step: Some(0.05), format: |v| format!("{v:.2}×"), ..Default::default() });
        };
        frame(&ctx, vec![], &mut draw);
        let track = registry::rect_of("dialog:slider_track:").unwrap_or_else(|| registry::rects("dialog:slider").first().expect("the slider").1);
        let at = egui::pos2(track.right() + 30.0, track.center().y);
        frame(&ctx, pointer(at, true), &mut draw);
        frame(&ctx, pointer(at, false), &mut draw);
        frame(&ctx, vec![egui::Event::Text(typed.into())], &mut draw);
        frame(&ctx, key(egui::Key::Enter), &mut draw);
        frame(&ctx, vec![], &mut draw);
        assert!((value - expected).abs() < 1e-3, "typed {typed}: {value}");
    }
}

/// At either endpoint there must be just the token thumb and track: a native handle's
/// last column used to survive beside the value box at the maximum (#5708).
#[test]
fn slider_endpoints_have_no_duplicate_native_handle_or_rail_and_keep_the_editor() {
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        for show_value in [false, true] {
            for endpoint in [0.0, 2.0] {
                let ctx = crate::test_support::context();
                let mut value = endpoint;
                let output = slider_test_frame(&ctx, vec![], |ui| {
                    slider(ui, &mut value, 0.0..=2.0, Slider { step: Some(0.05), show_value, ..Default::default() });
                });
                let hit = registry::rect_of("dialog:slider_track:").expect("slider track");
                assert_slider_paint(&output.shapes, hit, Tokens::get(), endpoint, show_value, 1.0);
                assert_eq!(value, endpoint);
            }
        }
    }
    solidcraft_theme::set_dark(previous);
}

#[test]
fn narrow_sliders_do_not_retain_native_chrome_when_the_handle_range_reverses() {
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        for width in [24.0, 28.0] {
            for saved in [0.0, 0.73123456789, 2.0] {
                let ctx = crate::test_support::context();
                let mut value = saved;
                let output = slider_test_frame(&ctx, vec![], |ui| {
                    ui.set_width(width);
                    slider(ui, &mut value, 0.0..=2.0, Slider { show_value: false, ..Default::default() });
                });
                let hit = registry::rect_of("dialog:slider_track:").expect("narrow slider track");
                assert!(hit.width() < 28.0, "the fixture must constrain the native track");
                assert_slider_paint(&output.shapes, hit, Tokens::get(), saved, false, 1.0);
                assert_eq!(value, saved);
            }
        }
    }
    solidcraft_theme::set_dark(previous);
}

fn slider_test_frame(ctx: &egui::Context, events: Vec<egui::Event>, mut add: impl FnMut(&mut Ui)) -> egui::FullOutput {
    registry::clear_handles();
    crate::test_support::raw_frame(
        ctx,
        egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 200.0))), events, focused: true, ..Default::default() },
        |ui| {
            ui.set_width(280.0);
            scope(ui, &mut add);
        },
    )
}

/// Assert observable paint geometry, including absence of a surface-coloured backing.
/// `shapes` is only the slider's paint span; parent/sibling paints are checked separately.
fn assert_slider_paint(shapes: &[egui::epaint::ClippedShape], hit: Rect, t: Tokens, value: f64, show_value: bool, opacity: f32) {
    let track = Rect::from_center_size(hit.center(), vec2((hit.width() - 2.0 * hit.height() / 2.5).max(0.0), t.space_4));
    let center = pos2(egui::lerp(track.x_range(), (value / 2.0) as f32), track.center().y);
    let circles: Vec<_> = shapes.iter().filter_map(|s| if let egui::Shape::Circle(c) = &s.shape { Some(c) } else { None }).collect();
    assert_eq!(circles.len(), 1, "no duplicate native handle, even at the very edge");
    let thumb = circles[0];
    assert_eq!(thumb.center, center, "the custom thumb reaches the native input endpoints");
    assert_eq!(thumb.radius, t.space_8);
    assert_eq!(thumb.fill, t.control_fill.gamma_multiply(opacity));
    assert_eq!(thumb.stroke, egui::Stroke::new(t.space_2, t.form_primary.gamma_multiply(opacity)));
    let rails: Vec<_> = shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.rect.left() < hit.right() => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(rails.len(), 2, "only the token track and filled portion; no native rail or backing rectangle");
    assert_eq!(rails[0].rect, track);
    assert_eq!(rails[0].fill, t.dialog_rule.gamma_multiply(opacity));
    assert_eq!(rails[1].rect, Rect::from_min_max(track.min, pos2(center.x, track.bottom())));
    assert_eq!(rails[1].fill, t.form_primary.gamma_multiply(opacity));
    let editor: Vec<_> = shapes.iter().filter_map(|s| if let egui::Shape::Text(text) = &s.shape { Some(text) } else { None }).collect();
    if show_value {
        assert!(
            editor.iter().any(|text| text.galley.text() == format!("{value:.2}")),
            "the native value editor must remain painted: {:?}",
            editor.iter().map(|text| text.galley.text()).collect::<Vec<_>>()
        );
        assert!(editor.iter().all(|text| text.pos.x > hit.right()), "the editor must remain beside the track");
        assert!(shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect.left() > hit.right())), "native editor chrome survives");
    } else {
        assert!(editor.is_empty(), "show_value(false) still hides the editor");
    }
}

#[test]
fn slider_preserves_translucent_parent_paints_and_inherited_opacity_without_a_backing_rectangle() {
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        for translucent in [false, true] {
            let mut t = Tokens::get();
            if translucent {
                t.apply_panel_opacity(40.0);
                assert!(t.dialog_body.a() < 255);
            }
            let _tokens = solidcraft_theme::scoped_tokens(t);
            for opacity in [1.0, 0.45] {
                for show_value in [false, true] {
                    for saved in [0.0, 0.73123456789, 2.0] {
                        let ctx = crate::test_support::context();
                        let mut value = saved;
                        slider_test_frame(&ctx, vec![], |ui| {
                            slider(ui, &mut value, 0.0..=2.0, Slider { show_value, ..Default::default() });
                        });
                        let hit = registry::rect_of("dialog:slider_track:").expect("slider track");
                        slider_test_frame(&ctx, vec![], |ui| {
                            ui.multiply_opacity(opacity);
                            // A synthetic parent callback stands in for background effects;
                            // this test observes paint retention, without invoking a GPU.
                            ui.painter().add(egui::Shape::Vec(vec![
                                egui::Shape::rect_filled(hit.expand(12.0), t.control_radius, t.dialog_body),
                                egui::Shape::Callback(egui::PaintCallback { rect: hit, callback: std::sync::Arc::new(()) }),
                            ]));
                            // Earlier sibling paints deliberately have the native signature.
                            ui.painter().rect_filled(
                                Rect::from_center_size(hit.center(), vec2(hit.width(), ui.spacing().slider_rail_height)),
                                t.control_radius,
                                t.control_fill,
                            );
                            ui.painter().circle_filled(hit.center(), hit.height() / 2.5, t.control_fill);
                            let layer = ui.layer_id();
                            let parent = ui.ctx().graphics(|g| g.get(layer).expect("parent paints").all_entries().cloned().collect::<Vec<_>>());
                            slider(ui, &mut value, 0.0..=2.0, Slider { show_value, ..Default::default() });
                            assert_eq!(ui.opacity(), opacity, "slider must retain the parent's painter opacity");
                            ui.ctx().graphics(|g| {
                                let shapes: Vec<_> = g.get(layer).expect("slider paints").all_entries().cloned().collect();
                                assert_eq!(&shapes[..parent.len()], &parent, "parent callback/fill and earlier siblings must survive unchanged");
                                assert_slider_paint(&shapes[parent.len()..], hit, t, saved, show_value, opacity);
                            });
                            ui.painter().circle_filled(hit.right_center(), t.space_2, t.form_dim);
                            assert_eq!(ui.opacity(), opacity, "following siblings inherit the same opacity");
                        });
                        assert_eq!(value, saved, "painting preserves fractional saved values");
                    }
                }
            }
        }
    }
    solidcraft_theme::set_dark(previous);
}

#[test]
fn clipping_out_the_native_track_preserves_the_editor_when_the_paint_signature_differs() {
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        let ctx = crate::test_support::context();
        let mut value = 1.0;
        slider_test_frame(&ctx, vec![], |ui| {
            slider(ui, &mut value, 0.0..=2.0, Default::default());
        });
        let hit = registry::rect_of("dialog:slider_track:").expect("slider track");
        let output = slider_test_frame(&ctx, vec![], |ui| {
            // egui omits its rail/handle when only the editor intersects the clip.
            // The first native shapes are now editor paints and must survive.
            ui.set_clip_rect(ui.clip_rect().with_min_x(hit.right() + 1.0));
            slider(ui, &mut value, 0.0..=2.0, Default::default());
        });
        assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect.left() > hit.right())));
        assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(text) if text.galley.text() == "1.00")));
        assert_eq!(output.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::Circle(_))).count(), 1, "only the clipped custom thumb is added");
        assert_eq!(value, 1.0);
    }
    solidcraft_theme::set_dark(previous);
}

#[test]
fn slider_keyboard_focus_and_accessibility_keep_native_steps_and_editor_focus() {
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        for translucent in [false, true] {
            let mut t = Tokens::get();
            if translucent {
                t.apply_panel_opacity(40.0);
            }
            let _tokens = solidcraft_theme::scoped_tokens(t);
            for show_value in [false, true] {
                let ctx = crate::test_support::context();
                ctx.enable_accesskit();
                let value = std::cell::Cell::new(1.0_f64);
                let draw = |events| {
                    slider_test_frame(&ctx, events, |ui| {
                        let mut next = value.get();
                        slider(ui, &mut next, 0.0..=2.0, Slider { step: Some(0.05), show_value, ..Default::default() });
                        value.set(next);
                    })
                };
                draw(vec![]);
                let idle = draw(vec![]);
                let tree = idle.platform_output.accesskit_update.as_ref().expect("native accessibility tree");
                let nodes: Vec<_> = tree.nodes.iter().filter(|(_, n)| n.role() == egui::accesskit::Role::Slider).collect();
                assert_eq!(nodes.len(), 1);
                let node = &nodes[0].1;
                assert_eq!(node.numeric_value(), Some(1.0));
                assert_eq!(node.min_numeric_value(), Some(0.0));
                assert_eq!(node.max_numeric_value(), Some(2.0));
                assert_eq!(node.numeric_value_step(), Some(0.05));
                assert!(!node.is_disabled());
                draw(test_support::key(egui::Key::Tab));
                draw(vec![]);
                let focus = ctx.memory(|m| m.focused()).expect("Tab focuses the slider");
                let focused = ctx.read_response(focus).expect("focused slider response");
                assert!(focused.has_focus());
                let hit = registry::rect_of("dialog:slider_track:").expect("slider track");
                assert!(hit.contains(focused.rect.center()));
                let changed = draw(test_support::key(egui::Key::ArrowRight));
                assert!((value.get() - 1.05).abs() < 1e-8);
                assert_eq!(ctx.memory(|m| m.focused()), Some(focus));
                assert_slider_paint(&changed.shapes, hit, Tokens::get(), value.get(), show_value, 1.0);
                draw(test_support::key(egui::Key::ArrowLeft));
                assert!((value.get() - 1.0).abs() < 1e-8);
                if show_value {
                    draw(test_support::key(egui::Key::Tab));
                    let editing = draw(vec![]);
                    let editor_id = ctx.memory(|m| m.focused()).expect("Tab reaches the native editor");
                    assert_ne!(editor_id, focus);
                    assert!(egui::TextEdit::load_state(&ctx, editor_id).is_some());
                    assert!(editing.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(text) if text.pos.x > hit.right())));
                    draw(vec![egui::Event::Text("1.75".into())]);
                    draw(test_support::key(egui::Key::Enter));
                    draw(vec![]);
                    assert!((value.get() - 1.75).abs() < 1e-8);
                }
                // The same native hit range still accepts pointer input after keyboard/editing.
                for (at, expected) in [(hit.left_center(), 0.0), (hit.center(), 1.0), (hit.right_center(), 2.0)] {
                    draw(test_support::pointer(at, true));
                    let released = draw(test_support::pointer(at, false));
                    assert!((value.get() - expected).abs() < 1e-8);
                    assert_slider_paint(&released.shapes, hit, Tokens::get(), expected, show_value, 1.0);
                }
            }
        }
    }
    solidcraft_theme::set_dark(previous);
}

#[test]
fn disabled_and_invisible_sliders_keep_native_input_and_paint_suppression() {
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        for show_value in [false, true] {
            for visible in [false, true] {
                let ctx = crate::test_support::context();
                ctx.enable_accesskit();
                let value = std::cell::Cell::new(0.73123456789);
                let draw = |events| {
                    slider_test_frame(&ctx, events, |ui| {
                        ui.add_enabled_ui(false, |ui| {
                            if !visible {
                                ui.set_invisible();
                            }
                            let mut next = value.get();
                            let response = slider(ui, &mut next, 0.0..=2.0, Slider { show_value, ..Default::default() });
                            assert!(!response.enabled());
                            assert!(!response.changed());
                            value.set(next);
                        });
                    })
                };
                draw(vec![]);
                let idle = draw(vec![]);
                let hit = registry::rect_of("dialog:slider_track:").expect("hidden slider still allocates its track");
                if visible {
                    let tree = idle.platform_output.accesskit_update.as_ref().expect("disabled accessibility tree");
                    assert!(tree.nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::Slider && n.is_disabled()));
                    let circles: Vec<_> =
                        idle.shapes.iter().filter_map(|s| if let egui::Shape::Circle(c) = &s.shape { Some(c) } else { None }).collect();
                    assert_eq!(circles.len(), 1, "disabled slider still has only the token thumb");
                    assert_eq!(circles[0].radius, Tokens::get().space_8);
                    assert_ne!(circles[0].fill, Tokens::get().control_fill, "native disabled fade remains active");
                } else {
                    assert!(idle.shapes.iter().all(|s| matches!(s.shape, egui::Shape::Noop)), "invisible slider paints no chrome or editor");
                }
                draw(test_support::pointer(hit.right_center(), true));
                draw(test_support::pointer(hit.right_center(), false));
                draw(test_support::key(egui::Key::Tab));
                draw(test_support::key(egui::Key::ArrowRight));
                draw(vec![egui::Event::Text("2".into())]);
                draw(test_support::key(egui::Key::Enter));
                assert_eq!(value.get(), 0.73123456789);
                assert!(ctx.memory(|m| m.focused()).is_none(), "disabled/invisible slider cannot take focus");
            }
        }
    }
    solidcraft_theme::set_dark(previous);
}

/// Selecting the value box and leaving it, or typing back what it shows, is not an edit: the
/// shown text is rounded for display, and reading it back would round the value.
#[test]
fn leaving_a_slider_value_box_untouched_keeps_the_exact_value() {
    for finish in ["blur", "enter", "retype"] {
        let ctx = crate::test_support::context();
        let start = 0.123_456_789;
        let mut value: f64 = start;
        let mut changed = false;
        let mut draw = |events| {
            let mut result = None;
            let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                scope(ui, |ui| {
                    let response = slider(ui, &mut value, 0.0..=1.0, Slider::default());
                    changed |= response.changed();
                    result = Some(response.rect);
                });
            });
            output.textures_delta.clear();
            result.unwrap()
        };
        let rect = draw(vec![]);
        let at = pos2(rect.right() - 4.0, rect.center().y);
        for pressed in [true, false] {
            draw(vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
            ]);
        }
        draw(vec![]);
        assert!(ctx.text_edit_focused(), "{finish}: the value box is being edited");
        if finish == "retype" {
            // Selecting the box selects its text, so typing replaces it.
            draw(vec![egui::Event::Text("0.12".into())]);
        }
        if finish == "blur" {
            let id = ctx.memory(|m| m.focused()).unwrap();
            ctx.memory_mut(|m| m.surrender_focus(id));
            draw(vec![]);
        } else {
            draw(vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        }
        draw(vec![]);
        assert_eq!((value, changed), (start, false), "{finish}");
    }
}

/// Text that was edited is read back, also when it ends as what the box shows.
#[test]
fn an_edited_slider_value_box_reads_its_text_back() {
    let ctx = crate::test_support::context();
    let mut value: f64 = 0.5;
    let mut draw = |events| {
        let mut result = None;
        let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            scope(ui, |ui| {
                result = Some(slider(ui, &mut value, 0.0..=1.0, Slider::default()).rect);
            });
        });
        output.textures_delta.clear();
        (result.unwrap(), value)
    };
    let (rect, _) = draw(vec![]);
    let at = pos2(rect.right() - 4.0, rect.center().y);
    for pressed in [true, false] {
        draw(vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
        ]);
    }
    draw(vec![]);
    assert_eq!(draw(vec![egui::Event::Text("0.123".into())]).1, 0.123);
    // Deleting the last digit leaves "0.12", which is also how 0.123 is shown.
    let backspace = egui::Event::Key { key: egui::Key::Backspace, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
    assert_eq!(draw(vec![backspace]).1, 0.12);
}

/// Typing and deleting inside one frame is an edit, and after an `f32` round trip the box
/// regenerates its text, which nobody typed.
#[test]
fn a_slider_value_box_commits_only_typed_text() {
    fn run<T: egui::emath::Numeric>(start: T, frames: Vec<Vec<egui::Event>>) -> f64 {
        let ctx = crate::test_support::context();
        let mut value = start;
        let mut draw = |events| {
            let mut result = None;
            let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                scope(ui, |ui| {
                    result = Some(slider(ui, &mut value, T::from_f64(0.0)..=T::from_f64(1.0), Slider::default()).rect);
                });
            });
            output.textures_delta.clear();
            (result.unwrap(), value.to_f64())
        };
        let (rect, _) = draw(vec![]);
        let at = pos2(rect.right() - 4.0, rect.center().y);
        for pressed in [true, false] {
            draw(vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
            ]);
        }
        draw(vec![]);
        for events in frames {
            draw(events);
        }
        let id = ctx.memory(|m| m.focused()).unwrap();
        ctx.memory_mut(|m| m.surrender_focus(id));
        draw(vec![]);
        draw(vec![]).1
    }
    let text = |t: &str| egui::Event::Text(t.into());
    let backspace = egui::Event::Key { key: egui::Key::Backspace, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
    assert_eq!(run(0.123_456_789_f64, vec![vec![text("0.123"), backspace]]), 0.12);
    assert_eq!(run(0.5_f32, vec![vec![text("0.123")], vec![]]), f64::from(0.123_f32));
}

/// Typing `0.855` key by key across separate frames into an `f32` stepped slider with a unit
/// suffix (`{v:.3}×`, as in Preferences › Design › Drawings › True size calibration) sets 0.855
/// instead of clobbering the edit buffer at `0.8` (#28681). Editing with the unit suffix kept
/// also parses cleanly, while scaled percentage formatters do not misparse `100%` as `100`.
#[test]
fn typing_key_by_key_into_f32_stepped_slider_sets_exact_step() {
    let ctx = crate::test_support::context();
    let mut value: f32 = 1.0;
    let options = || Slider { step: Some(0.005), format: |v| format!("{v:.3}×"), ..Default::default() };
    let mut draw = |events| {
        let mut result = None;
        let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            scope(ui, |ui| {
                result = Some(slider(ui, &mut value, 0.5_f32..=2.0_f32, options()).rect);
            });
        });
        output.textures_delta.clear();
        (result.unwrap(), value)
    };
    let (rect, _) = draw(vec![]);
    let at = pos2(rect.right() - 4.0, rect.center().y);
    for pressed in [true, false] {
        draw(vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
        ]);
    }
    draw(vec![]);
    assert!(ctx.text_edit_focused());
    // Type `0.855` one keystroke per frame, matching real user typing.
    for ch in ["0", ".", "8", "5", "5"] {
        draw(vec![egui::Event::Text(ch.into())]);
    }
    draw(vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    let (_, got) = draw(vec![]);
    assert!((got - 0.855_f32).abs() < 1e-6, "expected 0.855 after key-by-key typing, got {got}");

    // Typing a value that retains the display suffix (`×`) also commits cleanly.
    for pressed in [true, false] {
        draw(vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
        ]);
    }
    draw(vec![]);
    draw(vec![egui::Event::Text("1.235×".into())]);
    draw(vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    let (_, got_suffix) = draw(vec![]);
    assert!((got_suffix - 1.235_f32).abs() < 1e-6, "expected 1.235 with suffix, got {got_suffix}");

    // A scaled percentage formatter (`{:.0}%` of `v * 100.0`) must not strip `%` as unscaled.
    let ctx_pct = crate::test_support::context();
    let mut scale: f32 = 1.0;
    let mut draw_pct = |events| {
        let mut result = None;
        let mut output = ctx_pct.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            scope(ui, |ui| {
                result = Some(
                    slider(
                        ui,
                        &mut scale,
                        0.5_f32..=2.5_f32,
                        Slider { step: Some(0.25), format: |v| format!("{:.0}%", v * 100.0), ..Default::default() },
                    )
                    .rect,
                );
            });
        });
        output.textures_delta.clear();
        result.unwrap()
    };
    let r_pct = draw_pct(vec![]);
    let p_pct = pos2(r_pct.right() - 4.0, r_pct.center().y);
    for pressed in [true, false] {
        draw_pct(vec![
            egui::Event::PointerMoved(p_pct),
            egui::Event::PointerButton { pos: p_pct, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
        ]);
    }
    draw_pct(vec![]);
    draw_pct(vec![egui::Event::Text("100%".into())]);
    draw_pct(vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    draw_pct(vec![]);
    assert!((scale - 1.0_f32).abs() < 1e-6, "scaled percent suffix must not clamp to max: got {scale}");
}

/// Dragging a stepped slider pixel by pixel at 100% scale (1 px per point) reaches every
/// `0.005` step, including odd half-steps such as `0.815`, `0.835`, `0.855` and `0.875` that
/// egui's `smart_aim` otherwise jumped over (#28681).
#[test]
fn dragging_stepped_slider_pixel_by_pixel_reaches_odd_steps() {
    let ctx = crate::test_support::context();
    let mut value: f32 = 1.0;
    let width = 440.0;
    let options = || Slider { step: Some(0.005), format: |v| format!("{v:.3}×"), ..Default::default() };
    let mut draw = |events| {
        let mut result = None;
        let mut output = ctx.run_ui(
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 200.0))), events, ..Default::default() },
            |ui| {
                ui.set_width(width);
                scope(ui, |ui| {
                    result = Some(slider(ui, &mut value, 0.5_f32..=2.0_f32, options()).rect);
                });
            },
        );
        output.textures_delta.clear();
        (result.unwrap(), value)
    };
    // Ensure 1 px per point (`pixels_per_point = 1.0`), matching the 100% scale report.
    ctx.set_pixels_per_point(1.0);
    let (rect, _) = draw(vec![]);
    let y = rect.center().y;
    let start_x = rect.left() + 8.0;
    draw(vec![
        egui::Event::PointerMoved(pos2(start_x, y)),
        egui::Event::PointerButton { pos: pos2(start_x, y), button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
    ]);
    let mut seen = std::collections::BTreeSet::new();
    let x_end = (rect.right() - 70.0).ceil() as i32;
    for px in (rect.left().floor() as i32)..=x_end {
        let (_, v) = draw(vec![egui::Event::PointerMoved(pos2(px as f32, y))]);
        seen.insert((f64::from(v) * 1000.0).round() as i32);
    }
    draw(vec![egui::Event::PointerButton {
        pos: pos2(x_end as f32, y),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    }]);
    for target in [805, 815, 825, 835, 845, 855, 865, 875] {
        assert!(seen.contains(&target), "pixel drag skipped step {:.3}; reached {:?}", f64::from(target) / 1000.0, seen);
    }
}

/// Integer mode overrides an explicit fractional step to `1.0`, and integral value types
/// round typed fractions to the nearest integer instead of truncating (`#28681`).
#[test]
fn integer_and_integral_sliders_use_effective_step_and_round_typed_values() {
    use crate::test_support::*;
    // 1. f64 slider with `integer: true` and fractional `step: Some(0.8)`:
    //    `widget.integer()` sets effective step to `1.0`, so typing "1.3" stores 1.0 (not 2.0).
    let ctx = context();
    let mut f_val: f64 = 0.0;
    let mut draw_f = |ui: &mut Ui| {
        slider(ui, &mut f_val, 0.0..=10.0, Slider { step: Some(0.8), integer: true, ..Default::default() });
    };
    frame(&ctx, vec![], &mut draw_f);
    let track = registry::rect_of("dialog:slider_track:").expect("f64 slider track");
    let at = pos2(track.right() + 30.0, track.center().y);
    frame(&ctx, pointer(at, true), &mut draw_f);
    frame(&ctx, pointer(at, false), &mut draw_f);
    frame(&ctx, vec![egui::Event::Text("1.3".into())], &mut draw_f);
    frame(&ctx, key(egui::Key::Enter), &mut draw_f);
    frame(&ctx, vec![], &mut draw_f);
    assert_eq!(f_val, 1.0, "integer: true must snap to effective step 1.0, not 0.8");

    // 2. Integral `u32` slider with `Slider::default()`:
    //    typing "1.9" rounds to 2 (matching egui's implicit integer mode) instead of truncating to 1.
    let ctx_u = context();
    let mut u_val: u32 = 0;
    let mut draw_u = |ui: &mut Ui| {
        slider(ui, &mut u_val, 0..=10, Slider::default());
    };
    frame(&ctx_u, vec![], &mut draw_u);
    let track_u = registry::rect_of("dialog:slider_track:").expect("u32 slider track");
    let at_u = pos2(track_u.right() + 30.0, track_u.center().y);
    frame(&ctx_u, pointer(at_u, true), &mut draw_u);
    frame(&ctx_u, pointer(at_u, false), &mut draw_u);
    frame(&ctx_u, vec![egui::Event::Text("1.9".into())], &mut draw_u);
    frame(&ctx_u, key(egui::Key::Enter), &mut draw_u);
    frame(&ctx_u, vec![], &mut draw_u);
    assert_eq!(u_val, 2, "u32 slider must round 1.9 to 2 instead of truncating");
}

/// A slider's value box shows a real minus sign, and none on a value that rounds to zero, except
/// while it holds the keyboard: then its text is the one that is typed and copied, with `-`. The
/// keyboard on the slider itself leaves the minus sign.
#[test]
fn a_slider_value_box_shows_a_minus_sign_and_edits_a_hyphen() {
    for by_tab in [false, true] {
        for (exact, text) in [(-1.234_567, "-1.23"), (-0.001, "0.00")] {
            let minus = text.replace('-', "−");
            let ctx = crate::test_support::context();
            let mut value: f64 = exact;
            let mut changed = false;
            let mut draw =
                |events| slider_test_frame(&ctx, events, |ui| changed |= slider_preserving(ui, &mut value, -2.0..=2.0, Slider::default()).changed());
            let shown =
                |output: &egui::FullOutput| crate::test_support::text_shapes(output).map(|text| text.galley.text().to_owned()).collect::<Vec<_>>();
            assert_eq!(shown(&draw(vec![])), [minus.as_str()], "at rest");
            let track = registry::rect_of("dialog:slider_track:").expect("slider track");
            if by_tab {
                draw(test_support::key(egui::Key::Tab));
                assert_eq!(shown(&draw(vec![])), [minus.as_str()], "the keyboard on the slider");
                draw(test_support::key(egui::Key::Tab));
            } else {
                let at = registry::rect_of("dialog:slider:").expect("the slider").right_center() - vec2(6.0, 0.0);
                draw(test_support::pointer(at, true));
                draw(test_support::pointer(at, false));
            }
            let output = draw(vec![]);
            let focused = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).expect("the value box has the keyboard");
            assert!(focused.rect.left() >= track.right(), "tab {by_tab}: {:?} beside {track:?}", focused.rect);
            assert_eq!(shown(&output), [text], "tab {by_tab}: the text that is edited");
            let copied = draw(vec![egui::Event::Copy]).platform_output.commands.into_iter().find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text),
                _ => None,
            });
            assert_eq!(copied.as_deref(), Some(text), "tab {by_tab}: what it copies");
            draw(test_support::key(egui::Key::Enter));
            draw(vec![]);
            assert_eq!(shown(&draw(vec![])), [minus.as_str()], "tab {by_tab}: once it is left");
            assert_eq!((value, changed), (exact, false), "tab {by_tab}: only looked at");
        }
    }
}
