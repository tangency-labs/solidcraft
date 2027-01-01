use crate::test_support::*;
use crate::*;

use egui::Ui;
use solidcraft_ui_registry as registry;

#[test]
fn form_checkbox_hit_target_fits_an_overwide_scroll_body() {
    frame(&context(), vec![], |ui| {
        ui.set_width(502.0);
        let mut visible = ui.available_rect_before_wrap();
        visible.set_width(305.0);
        ui.set_clip_rect(visible);
        let response = form_checkbox_with_help(ui, "Flip vertical", false, None);
        assert!(visible.contains_rect(response.rect), "{visible:?} excludes {:?}", response.rect);
        assert!((response.rect.width() - 305.0).abs() < 0.1);
    });
}

#[test]
fn a_form_checkbox_label_longer_than_its_row_wraps_inside_it() {
    let ctx = context();
    let label = "Als Roboterkoordinatensystem exportieren";
    let output = raw_frame(&ctx, egui::RawInput::default(), |ui| {
        ui.set_width(150.0);
        ui.set_clip_rect(ui.available_rect_before_wrap());
        let t = solidcraft_theme::Tokens::get();
        let long = form_checkbox_with_help(ui, label, false, None).rect;
        assert!(long.height() > t.control_height, "the row grows for a second line: {long:?}");
        let short = form_checkbox_with_help(ui, "Flip", false, None).rect;
        assert_eq!(short.height(), t.control_height, "a label that fits keeps the row's height");
    });
    let drawn = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(text) if text.galley.job.text == label => Some((text.galley.rect.translate(text.pos.to_vec2()), s.clip_rect)),
            _ => None,
        })
        .expect("the label is drawn");
    assert!(drawn.1.expand(1.0).contains_rect(drawn.0), "the whole label is inside its clip: {drawn:?}");
}

#[test]
fn suggestion_popup_uses_the_screen_width_for_long_names() {
    use crate::choice::suggestion_width;

    assert_eq!(suggestion_width(120.0, 230.0, 810.0, 1200.0, 12.0), 810.0);
    assert_eq!(suggestion_width(120.0, 230.0, 810.0, 400.0, 12.0), 388.0);
    assert_eq!(suggestion_width(120.0, 230.0, 80.0, 1200.0, 12.0), 230.0);

    let ctx = context();
    let name = format!("Mount_{}_Left", "long_parameter_".repeat(7));
    let t = solidcraft_theme::Tokens::get();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 400.0));
    let anchor = egui::Rect::from_min_size(egui::pos2(1040.0, 50.0), egui::vec2(120.0, 28.0));
    let id = egui::Id::unique("long_parameter_popup");
    for _ in 0..3 {
        raw_frame(&ctx, egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
            popup_list(
                ui.ctx(),
                id,
                anchor,
                Some(0),
                &[PopupOption { text: &name, detail: "10 mm", kind: "Parameter", color: t.form_ink }],
                "Choose",
            );
        });
    }
    let rect = registry::rect_of("dialog:suggestions").unwrap();
    assert!(rect.width() > t.form_card_width * 2.5, "long name should outgrow the old fixed cap: {rect:?}");
    assert!(rect.left() >= screen.left() && rect.right() <= screen.right() + 1.0, "popup remains on screen: {rect:?}");
}

#[test]
fn swatch_picker_filters_titles_and_selects_original_option_indices() {
    let ctx = context();
    let texture = ctx.load_texture("synthetic", egui::ColorImage::filled([2, 2], egui::Color32::from_rgb(137, 61, 23)), Default::default());
    let titles = vec!["Oak".into(), "Walnut".into(), "White oak".into()];
    let textures = vec![Some(egui::load::SizedTexture::new(texture.id(), texture.resolution_vec2())); 3];
    let mut chosen = None;
    let mut draw = |ui: &mut Ui| {
        row(ui, "Finish", |ui| {
            swatch_picker(
                ui,
                "finish",
                &mut chosen,
                SwatchPicker { titles: &titles, textures: &textures, choose: "Choose…", search_hint: "Search finishes", preview: false },
            )
        });
    };
    frame(&ctx, vec![], &mut draw);
    let trigger = registry::handle_at("dialog:Finish").unwrap();
    frame(&ctx, pointer(trigger, true), &mut draw);
    frame(&ctx, pointer(trigger, false), &mut draw);
    frame(&ctx, vec![], &mut draw);
    let search = registry::handle_at("swatch:finish:search").unwrap();
    frame(&ctx, pointer(search, true), &mut draw);
    frame(&ctx, pointer(search, false), &mut draw);
    frame(&ctx, vec![egui::Event::Text("OaK".into())], &mut draw);
    registry::clear_handles();
    frame(&ctx, vec![], &mut draw);
    assert!(registry::handle_at("swatch:finish:option:0").is_some());
    assert!(registry::handle_at("swatch:finish:option:1").is_none());
    let oak = registry::handle_at("swatch:finish:option:2").unwrap();
    frame(&ctx, pointer(oak, true), &mut draw);
    frame(&ctx, pointer(oak, false), &mut draw);
    assert_eq!(chosen, Some(2));
}

/// The preview area is reserved from the first frame: highlighting an option, with nothing chosen,
/// must not move the tiles away from under the pointer.
#[test]
fn swatch_picker_preview_keeps_the_tiles_in_place_when_an_option_is_highlighted() {
    let ctx = context();
    let texture = ctx.load_texture("synthetic", egui::ColorImage::filled([2, 2], egui::Color32::from_rgb(20, 90, 160)), Default::default());
    let titles = vec!["Elbow".into(), "Tee".into(), "Cap".into()];
    let textures = vec![Some(egui::load::SizedTexture::new(texture.id(), texture.resolution_vec2())); 3];
    let mut chosen = None;
    let mut draw = |ui: &mut Ui| {
        row(ui, "Part", |ui| {
            swatch_picker(
                ui,
                "part",
                &mut chosen,
                SwatchPicker { titles: &titles, textures: &textures, choose: "Choose…", search_hint: "Search parts", preview: true },
            )
        });
    };
    frame(&ctx, vec![], &mut draw);
    let trigger = registry::handle_at("dialog:Part").unwrap();
    frame(&ctx, pointer(trigger, true), &mut draw);
    frame(&ctx, pointer(trigger, false), &mut draw);
    frame(&ctx, vec![], &mut draw);
    let tile = || registry::rect_of("swatch:part:tile:0").unwrap();
    let before = tile();
    let preview = registry::rect_of("swatch:part:preview").expect("the preview area is reserved with nothing highlighted");
    let over = registry::handle_at("swatch:part:option:2").unwrap();
    for _ in 0..4 {
        frame(&ctx, vec![egui::Event::PointerMoved(over)], &mut draw);
        assert_eq!(tile(), before, "tiles stay put as the highlighted option's picture appears");
        assert_eq!(registry::rect_of("swatch:part:preview"), Some(preview));
    }
    frame(&ctx, vec![egui::Event::PointerMoved(egui::pos2(-50.0, -50.0))], &mut draw);
    frame(&ctx, vec![], &mut draw);
    assert_eq!(tile(), before, "tiles stay put when the highlight goes away");
}

/// #23596: a search hides the large picture, so the matching tiles sit right under the search
/// box instead of below the popup's fold; and labels that differ only at their end (a size)
/// keep that end visible.
#[test]
fn swatch_picker_search_shows_results_under_the_search_box_and_label_ends() {
    let ctx = context();
    let texture = ctx.load_texture("synthetic", egui::ColorImage::filled([2, 2], egui::Color32::from_rgb(90, 90, 90)), Default::default());
    let titles: Vec<String> = ["Coude 90° à coller d25", "Vanne à bille FIP VEEIV d25", "Vanne à bille FIP VEEIV d32", "Vanne à bille FIP VEEIV d40"]
        .map(String::from)
        .to_vec();
    let textures = vec![Some(egui::load::SizedTexture::new(texture.id(), texture.resolution_vec2())); titles.len()];
    let mut chosen = None;
    let mut draw = |ui: &mut Ui| {
        row(ui, "Piece", |ui| {
            swatch_picker(
                ui,
                "piece",
                &mut chosen,
                SwatchPicker { titles: &titles, textures: &textures, choose: "Choose…", search_hint: "Search", preview: true },
            )
        });
    };
    frame(&ctx, vec![], &mut draw);
    let trigger = registry::handle_at("dialog:Piece").unwrap();
    frame(&ctx, pointer(trigger, true), &mut draw);
    frame(&ctx, pointer(trigger, false), &mut draw);
    frame(&ctx, vec![], &mut draw);
    assert!(registry::rect_of("swatch:piece:preview").is_some(), "the large picture shows before a search");
    let search = registry::rect_of("swatch:piece:search").unwrap();
    frame(&ctx, pointer(search.center(), true), &mut draw);
    frame(&ctx, pointer(search.center(), false), &mut draw);
    frame(&ctx, vec![egui::Event::Text("Vanne".into())], &mut draw);
    let output = frame_output(&ctx, vec![], &mut draw);
    assert!(registry::rect_of("swatch:piece:preview").is_none(), "the large picture gives way while searching");
    let first = registry::rect_of("swatch:piece:tile:1").expect("the first match is drawn");
    let t = solidcraft_theme::Tokens::get();
    assert!(first.top() - search.bottom() < t.control_height, "the first match {first:?} sits right under the search box {search:?}");
    assert!(registry::rect_of("swatch:piece:tile:0").is_none(), "the elbow does not match");
    let texts: Vec<String> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.job.text.clone()),
            _ => None,
        })
        .collect();
    for size in ["d25", "d32", "d40"] {
        assert!(texts.iter().any(|text| text.trim_end().ends_with(size)), "a label ends with {size}: {texts:?}");
    }
}

#[test]
fn segmented_allocates_only_its_reserved_row() {
    for layout in [egui::Layout::top_down(egui::Align::Min), egui::Layout::left_to_right(egui::Align::Center)] {
        for width in [160.0, 320.0, 640.0] {
            for enabled in [&[][..], &[true, false, true, false][..], &[false; 4][..]] {
                let ctx = crate::test_support::context();
                frame(&ctx, vec![], |ui| {
                    let bounds = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(width, 120.0));
                    let builder = || egui::UiBuilder::new().max_rect(bounds).layout(layout);
                    let mut expected = ui.new_child(builder());
                    let mut actual = ui.new_child(builder());
                    expected.allocate_exact_size(egui::vec2(width, row_height()), egui::Sense::hover());
                    let mut selected = 0;
                    assert!(!segmented(&mut actual, &mut selected, &["A", "B", "C", "D"], Segments { enabled, ..Default::default() }));
                    assert_eq!(actual.min_rect(), expected.min_rect(), "segments must not expand the parent bounds");
                    assert_eq!(actual.cursor(), expected.cursor(), "segments must not advance the parent beyond the row");
                    let next = egui::vec2(24.0, 20.0);
                    assert_eq!(
                        actual.allocate_exact_size(next, egui::Sense::hover()).0,
                        expected.allocate_exact_size(next, egui::Sense::hover()).0,
                        "the following control must retain its allocation"
                    );
                });
            }
        }
    }
}

#[test]
fn segmented_click_respects_parent_and_option_availability() {
    for parent_enabled in [false, true] {
        // Missing availability entries retain the enabled default.
        for enabled in [&[][..], &[true][..], &[true, true][..], &[true, false][..]] {
            let ctx = crate::test_support::context();
            registry::clear_handles();
            let mut selected = 0;
            let mut changed = false;
            let mut draw = |ui: &mut Ui| {
                if !parent_enabled {
                    ui.disable();
                }
                row(ui, "Availability", |ui| {
                    changed |= segmented(ui, &mut selected, &["A", "B"], Segments { enabled, ..Default::default() });
                });
            };
            frame(&ctx, vec![], &mut draw);
            let pos = registry::handle_at("dialog:Availability:B").expect("disabled segments still publish targets");
            frame(&ctx, pointer(pos, true), &mut draw);
            frame(&ctx, pointer(pos, false), &mut draw);
            let should_change = parent_enabled && enabled.get(1).copied().unwrap_or(true);
            assert_eq!(selected, usize::from(should_change));
            assert_eq!(changed, should_change);
        }
    }
}

#[test]
fn segmented_availability_keeps_unsupported_options_visible_and_inert() {
    let ctx = crate::test_support::context();
    let mut selected = 1;
    let mut draw = |ui: &mut Ui| {
        row(ui, "Backdrop availability", |ui| {
            segmented(
                ui,
                &mut selected,
                &["World", "Colour", "Gradient", "Clear"],
                Segments { enabled: &[false, true, false, true], ..Default::default() },
            );
        });
    };
    frame(&ctx, vec![], &mut draw);
    for option in ["World", "Gradient"] {
        let pos = registry::handle_at(&format!("dialog:Backdrop availability:{option}")).unwrap();
        frame(&ctx, pointer(pos, true), &mut draw);
        frame(&ctx, pointer(pos, false), &mut draw);
    }
    assert_eq!(selected, 1);
}

#[test]
fn segmented_click_changes_selection_and_keeps_all_choices_visible() {
    let ctx = crate::test_support::context();
    let mut selected = 0;
    let mut draw = |ui: &mut Ui| {
        row(ui, "Continuity", |ui| segmented(ui, &mut selected, &["G1", "G2", "G3"], Default::default()));
    };
    frame(&ctx, vec![], &mut draw);
    let pos = registry::handle_at("dialog:Continuity:G2").unwrap();
    frame(&ctx, pointer(pos, true), &mut draw);
    frame(&ctx, pointer(pos, false), &mut draw);
    assert_eq!(selected, 1);
    let control = registry::rect_of("dialog:control:Continuity").unwrap();
    for option in ["G1", "G2", "G3"] {
        assert!(control.contains(registry::handle_at(&format!("dialog:Continuity:{option}")).unwrap()));
    }
}

/// A click chooses an option of an icon row, and choosing the current one again is reported too.
#[test]
fn icon_options_choose_on_a_click_and_report_the_current_one_again() {
    let ctx = context();
    let (mut selected, mut picks) = (0, 0);
    let mut draw = |ui: &mut Ui| {
        picks += usize::from(row(ui, "Side", |ui| icon_options(ui, &mut selected, &["One", "Two", "Three"], &["one", "two", "three"])));
    };
    frame(&ctx, vec![], &mut draw);
    let pos = registry::handle_at("dialog:Side:Two").unwrap();
    for _ in 0..2 {
        frame(&ctx, pointer(pos, true), &mut draw);
        frame(&ctx, pointer(pos, false), &mut draw);
    }
    frame(&ctx, vec![], &mut draw);
    let row = registry::rect_of("dialog:segments:Side").unwrap();
    for option in ["One", "Two", "Three"] {
        assert!(row.contains(registry::handle_at(&format!("dialog:Side:{option}")).unwrap()), "{option} is in view");
    }
    assert_eq!(registry::handle_at("dialog:Side"), Some(pos), "the row's handle stands on the chosen option");
    assert_eq!((selected, picks), (1, 2));
}

/// An icon row is one stop for Tab, at the chosen option; the arrows choose the option beside it
/// and stop at the ends, and Tab goes on to the next control.
#[test]
fn icon_options_are_one_tab_stop_and_the_arrows_choose() {
    use egui::Key;
    let ctx = context();
    let mut selected = 1;
    let mut after = None;
    let mut press = |key: Option<Key>| {
        let events = key
            .map(|key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE })
            .into_iter()
            .collect();
        // The frame of the key, and one more for the focus it moves. Both draw one chosen option.
        for events in [events, vec![]] {
            let output = frame_output(&ctx, events, |ui| {
                row(ui, "Side", |ui| icon_options(ui, &mut selected, &["One", "Two", "Three"], &["one", "two", "three"]));
                after = Some(ui.button("After").id);
            });
            assert_eq!(chosen_fills(&output), 1, "{key:?} draws one option as chosen");
        }
        (selected, ctx.memory(|memory| memory.focused()), after)
    };
    press(None);
    let (_, focused, button) = press(Some(Key::Tab));
    assert!(focused.is_some() && focused != button, "Tab stops at the row");
    for (key, want) in [(Key::ArrowRight, 2), (Key::ArrowRight, 2), (Key::ArrowLeft, 1), (Key::ArrowUp, 0), (Key::ArrowLeft, 0), (Key::ArrowDown, 1)]
    {
        let (chosen, focused, button) = press(Some(key));
        assert_eq!(chosen, want, "{key:?}");
        assert!(focused.is_some() && focused != button, "{key:?} keeps the focus in the row");
    }
    let (chosen, focused, button) = press(Some(Key::Tab));
    assert_eq!((chosen, focused), (1, button), "the next Tab leaves the row");
}

/// How many options of an icon row a frame drew as chosen.
fn chosen_fills(output: &egui::FullOutput) -> usize {
    let chosen = solidcraft_theme::Tokens::get().selected_bg;
    output.shapes.iter().filter(|clipped| matches!(&clipped.shape, egui::Shape::Rect(rect) if rect.fill == chosen)).count()
}

/// Arrows in frames that follow each other directly stay in the row, at its end too, and the
/// row's handle stands on the new choice in the frame that makes it.
#[test]
fn icon_options_keep_the_focus_when_arrows_come_in_consecutive_frames() {
    let ctx = context();
    let mut selected = 1;
    let mut below = None;
    let mut step = |events| {
        frame(&ctx, events, |ui| {
            row(ui, "Side", |ui| icon_options(ui, &mut selected, &["One", "Two", "Three"], &["one", "two", "three"]));
            // As wide as the row, so it is straight below the last option.
            below = Some(ui.add_sized([ui.available_width(), 20.0], egui::Button::new("Below")).id);
        });
        assert_eq!(
            registry::handle_at("dialog:Side"),
            registry::handle_at(&format!("dialog:Side:{}", ["One", "Two", "Three"][selected])),
            "the row's handle stands on the chosen option"
        );
        (selected, ctx.memory(|memory| memory.focused()), below)
    };
    step(vec![]);
    step(key(egui::Key::Tab));
    step(vec![]);
    let (chosen, on_last, _) = step(key(egui::Key::ArrowDown));
    assert_eq!(chosen, 2);
    for _ in 0..2 {
        let (chosen, focused, below) = step(key(egui::Key::ArrowDown));
        assert_eq!((chosen, focused), (2, on_last), "the focus stays on the last option");
        assert_ne!(focused, below);
    }
}

/// Hovering an icon of a row that has help shows the help too, under the name.
#[test]
fn icon_options_show_the_help_of_their_row_on_hover() {
    let ctx = context();
    ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    let mut selected = 0;
    let mut at = egui::Pos2::ZERO;
    let mut texts = Vec::new();
    for pass in 0..8 {
        let events = if pass == 0 { vec![] } else { vec![egui::Event::PointerMoved(at)] };
        let output = raw_frame(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
            crate::with_row_label_tooltip(ui, "What each side does.", |ui| {
                row(ui, "Side", |ui| icon_options(ui, &mut selected, &["One", "Two"], &["one", "two"]));
            });
        });
        at = registry::handle_at("dialog:Side:Two").unwrap();
        texts.clear();
        for clipped in &output.shapes {
            each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Text(text) = shape {
                    texts.push(text.galley.text().to_string());
                }
            });
        }
    }
    assert!(texts.iter().any(|text| text == "Two\n\nWhat each side does."), "{texts:?}");
}

/// Hovering an icon shows the name of its option.
#[test]
fn icon_options_name_themselves_on_hover() {
    let ctx = context();
    ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    let mut selected = 0;
    let mut at = egui::Pos2::ZERO;
    let mut texts = Vec::new();
    for pass in 0..8 {
        let events = if pass == 0 { vec![] } else { vec![egui::Event::PointerMoved(at)] };
        let output = raw_frame(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
            row(ui, "Side", |ui| icon_options(ui, &mut selected, &["One", "Two"], &["one", "two"]));
        });
        at = registry::handle_at("dialog:Side:Two").unwrap();
        texts.clear();
        for clipped in &output.shapes {
            each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Text(text) = shape {
                    texts.push(text.galley.text().to_string());
                }
            });
        }
    }
    assert!(texts.iter().any(|text| text == "Two"), "{texts:?}");
    assert!(!texts.iter().any(|text| text == "One"), "only the hovered option is named: {texts:?}");
}

#[test]
fn optional_field_keeps_empty_default_and_options_use_two_columns() {
    let ctx = crate::test_support::context();
    let mut value = String::new();
    let (mut flip, mut copy) = (false, true);
    frame(&ctx, vec![], |ui| {
        row(ui, "Depth", |ui| hint_field(ui, &mut value, "to the next face"));
        options(ui, "options", &mut [("Flip", &mut flip), ("Create Copy", &mut copy)]);
    });
    assert!(value.is_empty(), "displaying a hint must not introduce a parameter");
    let first = registry::handle_at("dialog:Flip").unwrap();
    let second = registry::handle_at("dialog:Create Copy").unwrap();
    assert_eq!(first.y, second.y);
    assert!(second.x > first.x);
    let mut draw = |ui: &mut Ui| options(ui, "options", &mut [("Flip", &mut flip), ("Create Copy", &mut copy)]);
    frame(&ctx, vec![], &mut draw);
    let first = registry::handle_at("dialog:Flip").unwrap();
    frame(&ctx, pointer(first, true), &mut draw);
    frame(&ctx, pointer(first, false), &mut draw);
    assert!(flip && copy);
}

/// A scrollbar that takes its width from the page, coming and going, narrows the row by that width; the
/// choice between the segments and the dropdown must not flip because of that, only because the row
/// really is too narrow.
#[test]
fn segments_stay_segments_when_a_scrollbar_appears_and_disappears() {
    let options = ["Origin", "View center", "Point under the cursor"];
    let solid = egui::style::ScrollStyle::solid();
    let scrollbar = solid.allocated_width();
    assert!(scrollbar > 0.0);
    let fresh = || {
        let ctx = crate::test_support::context();
        ctx.all_styles_mut(|style| style.spacing.scroll = solid);
        ctx
    };
    let form = |ctx: &egui::Context, width: f32| {
        registry::clear_handles();
        let mut selected = 0;
        frame(ctx, vec![], &mut |ui: &mut Ui| {
            ui.allocate_ui(egui::vec2(width, 60.0), |ui| {
                row(ui, "Orbit around", |ui| segmented(ui, &mut selected, &options, Default::default()));
            });
        });
        registry::rect_of("dialog:segments:Orbit around").is_some()
    };
    // The width where the segments just fit, found without any memory of an earlier frame being
    // anything but the generous start (so it is the width less one scrollbar).
    let strict = (200..1200).map(|w| w as f32).find(|&w| form(&fresh(), w) && form(&fresh(), w + scrollbar + 1.0)).expect("a width fits");
    // From wherever it starts, with and without the scrollbar's width taken off, the form holds.
    for start in [strict + scrollbar, strict + scrollbar + 3.0] {
        let ctx = fresh();
        for width in [start, start - scrollbar, start, start - scrollbar, start - scrollbar] {
            assert!(form(&ctx, width), "start {start}: segments at {width}");
        }
    }
    // Really too narrow (more than the scrollbar short), it is the dropdown, and it comes back when widened.
    let ctx = fresh();
    assert!(!form(&ctx, strict - 3.0 * scrollbar) && !form(&ctx, strict - 3.0 * scrollbar), "far too narrow: the dropdown");
    assert!(form(&ctx, strict + scrollbar + 3.0), "wide again: segments");
}

#[test]
fn beveled_segments_share_fill_corners_at_internal_joins() {
    use egui::{Color32, Shape};
    use solidcraft_theme::Tokens;
    let mut t = Tokens::light();
    t.control_radius = 8;
    t.borders.bevel = Some(solidcraft_theme::Bevel {
        width: 0.5,
        highlight: Color32::WHITE,
        light: Color32::LIGHT_GRAY,
        shadow: Color32::GRAY,
        dark_shadow: Color32::BLACK,
    });
    let _restore = solidcraft_theme::scoped_tokens(t);
    for selected in 0..3 {
        let ctx = crate::test_support::context();
        let mut selected = selected;
        let output = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
            ui.set_width(300.0);
            segmented(ui, &mut selected, &["Left", "Middle", "Right"], Default::default());
        });
        let fill = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Rect(r) if r.fill == t.selected_bg => Some(r),
                _ => None,
            })
            .expect("selected segment fill");
        for edge in [fill.rect.left(), fill.rect.right()] {
            let internal = if edge == fill.rect.left() { selected > 0 } else { selected < 2 };
            if internal {
                // A rounded bevel used to curve away while selection filled the square
                // internal corner. Its top band must now reach the segment join.
                assert!(output.shapes.iter().any(|s| match &s.shape {
                    Shape::LineSegment { points, .. } =>
                        points.iter().any(|p| (p.y - fill.rect.top() - 0.25).abs() < 0.01 && (p.x - edge).abs() <= 0.26),
                    _ => false,
                }));
            }
        }
    }
}

#[test]
fn stage_chips_reserve_the_selected_weight_for_complete_labels_in_all_five_catalogs() {
    let ctx = crate::test_support::context();
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 120.0));
    for language in ["en", "ja", "zh", "de", "ko"] {
        let locale = solidcraft_ui_text::Locale::for_language(language);
        let labels: Vec<_> = ["render.stage_look", "render.stage_light", "render.stage_frame", "render.stage_output"]
            .iter()
            .map(|key| locale.text(key).to_string())
            .collect();
        for selected in 0..4 {
            let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), ..Default::default() }, |ui| {
                StageBar::row(ui, bounds, false, |ui| StageBar::header(ui, selected, &labels.iter().map(String::as_str).collect::<Vec<_>>(), &[]));
            });
            output.textures_delta.clear();
            let search = ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("sc_ribbon_search"))).unwrap();
            assert!((search.right() - (bounds.right() - solidcraft_theme::Tokens::get().space_6)).abs() < 1.0);
            for label in &labels {
                assert!(
                    output
                        .shapes
                        .iter()
                        .any(|shape| { matches!(&shape.shape,egui::Shape::Text(text) if text.galley.rows.iter().any(|row|row.text()==*label)) }),
                    "{language}, selected {selected}: complete stage label {label}"
                );
            }
        }
    }
}

#[test]
fn thumbnail_choice_states_share_geometry_and_publish_modified_and_running_indicators() {
    let ctx = crate::test_support::context();
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        solidcraft_theme::apply(&ctx);
        let mut dimensions = Vec::new();
        for (selected, modified, progress) in [(false, false, None), (true, false, None), (true, true, Some(0.4))] {
            registry::clear_handles();
            frame(&ctx, vec![], |ui| {
                let response = thumbnail_choice(ui, "shot", "Hero", ThumbnailChoice { selected, modified, progress, ..Default::default() });
                dimensions.push(response.rect.size());
            });
            assert_eq!(registry::rect_of("dialog:list:shot:modified").is_some(), modified);
            assert_eq!(registry::rect_of("dialog:list:shot:progress").is_some(), progress.is_some());
        }
        assert!(dimensions.iter().all(|size| *size == dimensions[0]));
        assert_eq!(dimensions[0].y, 38.0);
    }
    solidcraft_theme::set_dark(previous);
}

#[test]
fn thumbnail_choices_with_ready_images_preserve_names_and_full_chip_stride() {
    let ctx = crate::test_support::context();
    let texture = ctx.load_texture("shot", egui::ColorImage::filled([104, 60], egui::Color32::GRAY), Default::default());
    frame(&ctx, vec![], |ui| {
        ui.horizontal(|ui| {
            let first = thumbnail_choice(ui, "detail", "Detail", ThumbnailChoice { texture: Some(texture.id()), ..Default::default() });
            let second = thumbnail_choice(ui, "front", "Front", ThumbnailChoice { texture: Some(texture.id()), ..Default::default() });
            assert!(first.rect.right() <= second.rect.left(), "loaded images must not move the cursor back over the preceding name");
            assert!(first.rect.width() > 52.0 + 24.0, "reserve the shot name beside the thumbnail");
        });
    });
}

#[test]
fn save_shot_dashes_leave_rounded_corners_at_the_chip_radius() {
    fn endpoints(shape: &egui::Shape, color: egui::Color32, points: &mut Vec<egui::Pos2>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    endpoints(shape, color, points);
                }
            }
            egui::Shape::LineSegment { points: line, stroke } if stroke.color == color => points.extend(line),
            egui::Shape::Path(path) if matches!(path.stroke.color, egui::epaint::ColorMode::Solid(ink) if ink == color) => {
                points.extend(&path.points)
            }
            _ => {}
        }
    }
    let ctx = crate::test_support::context();
    let mut rect = egui::Rect::NOTHING;
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        rect = add_choice(ui, "Save Shot").rect;
    });
    let t = solidcraft_theme::Tokens::get();
    let mut points = Vec::new();
    for shape in &output.shapes {
        endpoints(&shape.shape, t.control_border, &mut points);
    }
    assert!(!points.is_empty());
    let border = rect.shrink(t.space_2);
    for corner in [border.left_top(), border.right_top(), border.right_bottom(), border.left_bottom()] {
        assert!(points.iter().all(|point| point.distance(corner) > f32::from(t.control_radius) / 4.0), "dashes must follow the rounded perimeter");
    }
    output.textures_delta.clear();
}

#[test]
fn segmented_unavailable_choices_remain_visible_and_cannot_change_selection() {
    let ctx = crate::test_support::context();
    let mut selected = 1;
    let mut draw = |ui: &mut Ui| {
        row(ui, "Quality", |ui| {
            segmented(
                ui,
                &mut selected,
                &["Draft", "Custom"],
                Segments { disabled_reasons: &[Some("waiting for the quality contract"), None], ..Default::default() },
            )
        });
    };
    frame(&ctx, vec![], &mut draw);
    let draft = registry::handle_at("dialog:Quality:Draft").unwrap();
    frame(&ctx, pointer(draft, true), &mut draw);
    frame(&ctx, pointer(draft, false), &mut draw);
    assert_eq!(selected, 1);
    assert!(registry::handle_at("dialog:Quality:Custom").is_some());
}

#[test]
fn output_radio_rows_keep_titles_summaries_and_disabled_choices_in_both_themes() {
    for dark in [false, true] {
        let tokens = if dark { solidcraft_theme::Tokens::dark() } else { solidcraft_theme::Tokens::light() };
        let _restore = solidcraft_theme::scoped_tokens(tokens);
        for language in ["en", "ja", "zh", "de", "ko"] {
            let locale = solidcraft_ui_text::Locale::for_language(language);
            let ctx = crate::test_support::context();
            let mut enabled = true;
            let mut clicked = false;
            let mut draw = |ui: &mut Ui| {
                ui.set_width(240.0);
                let response = ui
                    .add_enabled_ui(enabled, |ui| {
                        settings_choice_row(
                            ui,
                            &SettingsChoice {
                                icon: None,
                                key: "test:output:radio",
                                title: locale.text("render.size_full_hd"),
                                summary: "1920 × 1080",
                                detail: "Full HD",
                            },
                            true,
                        )
                    })
                    .inner;
                assert_eq!(response.rect.height(), 40.0);
                assert_eq!(response.rect.width(), 240.0);
                clicked |= response.clicked();
            };
            let output = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), &mut draw);
            let texts: Vec<_> = crate::test_support::text_shapes(&output).collect();
            let title = texts.iter().find(|text| text.galley.text() == locale.text("render.size_full_hd")).unwrap();
            let summary = texts.iter().find(|text| text.galley.text() == "1920 × 1080").unwrap();
            assert!(title.pos.x + title.galley.size().x <= summary.pos.x, "{language}: title must clear its summary");
            frame(&ctx, vec![], &mut draw);
            let point = registry::handle_at("test:output:radio").unwrap();
            frame(&ctx, pointer(point, true), &mut draw);
            frame(&ctx, pointer(point, false), &mut draw);
            assert!(clicked);
            enabled = false;
            clicked = false;
            let mut disabled = |ui: &mut Ui| {
                ui.add_enabled_ui(enabled, |ui| {
                    clicked |= settings_choice_row(
                        ui,
                        &SettingsChoice { icon: None, key: "test:output:radio", title: "4K", summary: "3840 × 2160", detail: "Over budget" },
                        false,
                    )
                    .clicked();
                });
            };
            frame(&ctx, vec![], &mut disabled);
            let point = registry::handle_at("test:output:radio").unwrap();
            frame(&ctx, pointer(point, true), &mut disabled);
            frame(&ctx, pointer(point, false), &mut disabled);
            assert!(!clicked);
        }
    }
}

/// A choice card's radio and icon sit on the middle of the title's first line, whatever the
/// font's line gap. Placed a fixed distance below the card's top, they sat above the title, and
/// further above Japanese drawn with Hiragino Sans, which has half an em of line gap.
#[test]
fn choice_card_radio_and_icon_sit_on_the_title_line() {
    let ctx = context();
    let choices = [SettingsChoice { key: "test:choice:all", icon: Some("warning"), title: "Do everything", summary: "Never asks", detail: "" }];
    let mut selected = 0;
    let output = raw_frame(&ctx, egui::RawInput::default(), |ui| {
        ui.set_width(320.0);
        settings_choices(ui, &choices, &mut selected);
    });
    let title = text_shapes(&output).find(|text| text.galley.text() == "Do everything").unwrap();
    let line = title.pos.y + title.galley.rows[0].rect().center().y;
    // The radio is the card's first circle; the icon is drawn after it.
    let mut radio = None;
    for clipped in &output.shapes {
        each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Circle(circle) = shape
                && radio.is_none()
            {
                radio = Some(circle.center.y);
            }
        });
    }
    let radio = radio.expect("the card draws its radio");
    let icon = registry::rect_of("test:choice:all:icon").unwrap().center().y;
    assert!((radio - line).abs() <= 0.5, "radio at {radio}, title line at {line}");
    assert!((icon - line).abs() <= 0.5, "icon at {icon}, title line at {line}");
}

/// #11089: a checkbox grid keeps its columns while the labels fit them, and gives up columns, down
/// to one, when the widest label would be cut ("..." in a translated dialog).
#[test]
fn a_checkbox_grid_gives_up_columns_for_labels_that_do_not_fit() {
    // Two columns in 300 px with an 8 px gap are 146 px each; 20 px go to the box and gap.
    let fits = |labels: &[f32], available: f32, wanted: usize| super::fitting_columns(labels, 20.0, available, 8.0, wanted);
    assert_eq!(fits(&[100.0, 120.0], 300.0, 2), 2, "short labels keep both columns");
    assert_eq!(fits(&[100.0, 126.0], 300.0, 2), 2, "a label that exactly fits its column keeps it");
    assert_eq!(fits(&[100.0, 127.0], 300.0, 2), 1, "a label a pixel too wide for a column takes the full row");
    assert_eq!(fits(&[100.0, 240.0], 300.0, 2), 1, "a long German label");
    assert_eq!(fits(&[100.0, 400.0], 300.0, 2), 1, "one column is the least, even when nothing fits");
    // Three columns step down to two before one.
    assert_eq!(fits(&[50.0, 70.0, 60.0], 300.0, 3), 3);
    assert_eq!(fits(&[50.0, 120.0, 60.0], 300.0, 3), 2);
    assert_eq!(fits(&[50.0, 120.0, 60.0], 300.0, 1), 1, "a single column stays one");
    assert_eq!(fits(&[], 300.0, 2), 2, "no labels, no change");
}

/// #9083: segments as wide as their words become a dropdown when the words don't fit, instead of
/// being cut off, and stay side by side when they do.
#[test]
fn proportional_segments_that_do_not_fit_become_a_dropdown() {
    for (width, side_by_side) in [(120.0, false), (400.0, true)] {
        let ctx = crate::test_support::context();
        frame(&ctx, vec![], |ui| {
            let bounds = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(width, 120.0));
            let mut row = ui.new_child(egui::UiBuilder::new().max_rect(bounds));
            let mut selected = 0;
            let config = Segments { proportional: true, targets: &["test:one", "test:two", "test:both"], ..Default::default() };
            assert!(!segmented(&mut row, &mut selected, &["One Side", "Two Sides", "Symmetric"], config));
            assert_eq!(solidcraft_ui_registry::rect_of("test:two").is_some(), side_by_side, "{width} points wide");
        });
    }
}

/// #9083: a keyboard choice in that dropdown closes it and gives the focus back to its field.
#[test]
fn a_keyboard_choice_closes_the_dropdown_in_place_of_segments() {
    let ctx = crate::test_support::context();
    let mut selected = 0;
    let mut picks = 0;
    let mut step = |events: Vec<egui::Event>| {
        frame(&ctx, events, |ui| {
            let bounds = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(120.0, 120.0));
            let mut row = ui.new_child(egui::UiBuilder::new().max_rect(bounds));
            let config = Segments { proportional: true, targets: &["test:one", "test:two", "test:both"], ..Default::default() };
            picks += usize::from(segmented(&mut row, &mut selected, &["One Side", "Two Sides", "Symmetric"], config));
        });
        (selected, picks, registry::rect_of("test:two").is_some(), ctx.memory(|m| m.focused()))
    };
    step(vec![]);
    let (.., open, trigger) = step(key(egui::Key::Tab));
    assert!(!open && trigger.is_some(), "Tab reaches the field");
    step(key(egui::Key::Enter));
    let (.., open, _) = step(vec![]);
    assert!(open, "Enter opens the list");
    for _ in 0..2 {
        step(key(egui::Key::Tab));
    }
    step(key(egui::Key::Enter));
    for _ in 0..30 {
        step(vec![]);
    }
    assert_eq!(step(vec![]), (1, 1, false, trigger), "the choice is made once, the list closed, the field focused");
}

/// A line to choose reads as a button with its state and takes the keyboard. Its text is marked by
/// a drag and copied, alone or on into the report line below it, and only a click chooses.
#[test]
fn a_line_to_choose_keeps_its_text_to_mark_and_copy() {
    use egui::{Event, Key, OutputCommand};
    const LINE: &str = "R  2.00 mm";
    const BELOW: &str = "Circumference  12.57 mm";
    let ctx = context();
    ctx.enable_accesskit();
    let mut time = 0.0;
    let mut step = |events: Vec<Event>| {
        // Slow enough that no two clicks are a double-click.
        time += 0.2;
        let mut clicked = false;
        let output = raw_frame(&ctx, egui::RawInput { time: Some(time), events, ..Default::default() }, |ui| {
            egui::Frame::NONE.inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                clicked |= line_picker(ui, "radius", LINE, true).clicked();
                text(ui, BELOW, Text::Report("below", false));
            });
        });
        (clicked, output.platform_output)
    };
    let copied = |output: &egui::PlatformOutput| {
        output.commands.iter().find_map(|c| if let OutputCommand::CopyText(text) = c { Some(text.clone()) } else { None })
    };
    step(vec![]);
    let tree = step(vec![]).1.accesskit_update.unwrap();
    let node = tree.nodes.iter().map(|(_, node)| node).find(|node| node.label() == Some(LINE)).unwrap();
    assert_eq!((node.role(), node.toggled()), (egui::accesskit::Role::Button, Some(egui::accesskit::Toggled::True)));

    let line = registry::rect_of("dialog:list:radius").unwrap();
    let below = registry::rect_of("dialog:report:below").unwrap();
    let start = egui::pos2(line.left() + 1.0, line.center().y);
    for (end, marked) in [(egui::pos2(line.right() - 1.0, start.y), vec![LINE]), (below.right_center() - egui::vec2(1.0, 0.0), vec![LINE, BELOW])] {
        let chosen = [pointer(start, true), vec![Event::PointerMoved(end)], pointer(end, false)].map(|events| step(events).0);
        assert_eq!(chosen, [false; 3], "a drag chooses nothing");
        let text = copied(&step(vec![Event::Copy]).1).unwrap();
        assert_eq!(text.lines().filter(|line| !line.is_empty()).collect::<Vec<_>>(), marked);
    }
    step(pointer(line.center(), true));
    assert!(step(pointer(line.center(), false)).0, "a click chooses");
    assert_eq!(copied(&step(vec![Event::Copy]).1).as_deref(), Some(LINE), "with nothing marked the clicked line is copied, as any label");
    ctx.memory_mut(|m| m.stop_text_input());
    step(key(Key::Tab));
    assert!(ctx.memory(|m| m.focused()).is_some(), "Tab reaches it");
    assert!(step(key(Key::Enter)).0, "Enter chooses");
}
