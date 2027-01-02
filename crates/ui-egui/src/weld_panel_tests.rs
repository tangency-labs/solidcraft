use super::*;
use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput, vec2};

fn render(ctx: &Context, state: &mut WeldPanelState, dark: bool, events: Vec<Event>) -> (WeldPanelEvent, Measurements) {
    solidcraft_theme::set_dark(dark);
    solidcraft_theme::apply(ctx);
    let t = Tokens::get();
    let mut result = None;
    let mut output =
        ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100.0, 3600.0))), events, ..Default::default() }, |ui| {
            ui.set_width(344.0);
            result = Some(sections::show_measured(ui, state, &t));
        });
    output.textures_delta.clear();
    assert!(!output.shapes.is_empty());
    result.expect("the frame rendered its card")
}

fn context() -> Context {
    crate::i18n::install();
    let ctx = Context::default();
    solidcraft_look::install(&ctx);
    ctx
}

fn section(m: &Measurements, name: &str) -> Rect {
    m.sections.iter().find(|(key, _)| *key == name).expect("section exists").1
}

fn close(actual: f32, expected: f32, tolerance: f32) {
    assert!((actual - expected).abs() <= tolerance, "{actual} differs from {expected} by more than {tolerance}");
}

#[test]
fn weld_panel_fillet_board_section_heights_and_order() {
    let ctx = context();
    let mut state = WeldPanelState::specimen(WeldType::Fillet, false);
    let (_, m) = render(&ctx, &mut state, false, vec![]);
    // Length (From/To) sits under the size on the types that build it
    let board = ["type", "where", "size", "length", "face", "advanced", "passes", "tolerances", "notices", "process"];
    println!(
        "Weld fillet measured heights: {:?}; total {}",
        m.sections.iter().map(|(key, rect)| (*key, rect.height())).collect::<Vec<_>>(),
        m.card.expect("card").height()
    );
    assert_eq!(m.sections.iter().map(|(key, _)| *key).collect::<Vec<_>>(), board.to_vec());
    close(m.card.expect("card").width(), 344.0, 0.5);
    for key in board {
        assert!(section(&m, key).height() > 0.0);
    }
    // Advanced is its own section now, between the finish and the process
    for pair in m.sections.windows(2) {
        close(pair[0].1.bottom(), pair[1].1.top(), 0.5);
    }
    close(m.card.expect("card").height(), 3600.0, 0.5);
}

/// W107: a long pick list scrolls after four rows, and a "Will create" row's label (the card
/// widens to fit it) never holds the picks.
#[test]
fn weld_panel_keeps_its_size_with_many_picks() {
    let ctx = context();
    let mut state = WeldPanelState::specimen(WeldType::Fillet, false);
    let picks: Vec<String> = (0..40).map(|k| format!("Body{k} edge {k}")).collect();
    let row = format!("W1 Fillet · {}", picks.join(", "));
    *state.pick_list() = picks;
    state.pick_roles = vec![0; 40];
    let _ = render(&ctx, &mut state, false, vec![]);
    let listed = |k: usize| solidcraft_ui_registry::rect_of(&format!("dialog:list:Geometry:{k}")).is_some();
    assert!(listed(0) && listed(3), "the first picks are listed");
    assert!(!listed(8), "the rest are scrolled to");
    let (weld, shown) = sections::named_and_picks(&row);
    assert_eq!(weld, "W1 Fillet");
    assert!(shown.starts_with("Body0 edge 0, ") && shown.chars().count() == 61, "{shown}");
    assert_eq!(sections::named_and_picks("W2 Spot"), ("W2 Spot", String::new()));
}

/// w531: in a card as high as a window the pick box is whole, and three spots picked are listed whole
/// inside their section (the list was cut to one and a half).
#[test]
fn weld_panel_shows_its_picks_whole_in_a_short_card_w531() {
    let ctx = context();
    solidcraft_theme::apply(&ctx);
    let mut state = WeldPanelState::specimen(WeldType::Spot, false);
    *state.pick_list() = (0..3).map(|k| format!("Upper sheet face {k}")).collect();
    state.pick_roles = vec![0; 3];
    let mut measured = None;
    let mut output = ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100.0, 900.0))), ..Default::default() }, |ui| {
        ui.set_width(344.0);
        ui.set_max_height(700.0);
        measured = Some(sections::show_measured(ui, &mut state, &Tokens::get()).1);
    });
    output.textures_delta.clear();
    let at = |key: &str| solidcraft_ui_registry::rect_of(key).unwrap_or_else(|| panic!("{key} is shown"));
    let (row, field) = (at("dialog:control:Geometry"), at("dialog:field:Geometry"));
    assert!(row.expand(0.5).contains_rect(field), "the box {field:?} is cut by its row {row:?}");
    let (card, last) = (measured.expect("card"), at("dialog:list:Geometry:2"));
    assert!(section(&card, "where").contains_rect(last), "the third pick {last:?} is cut");
}

#[test]
fn weld_panel_size_sketch_sits_on_top_and_its_boxes_line_up() {
    for typ in [WeldType::Fillet, WeldType::Butt, WeldType::Spot, WeldType::Plug, WeldType::Stud, WeldType::Surfacing] {
        for advanced in [false, true] {
            let ctx = context();
            let mut state = WeldPanelState::specimen(typ, advanced);
            let (_, m) = render(&ctx, &mut state, false, vec![]);
            let figure = m.figure.expect("figure");
            let content = m.content.expect("size content");
            let column = m.field_column.expect("field column");
            // the sketch centred at the top, the rows under it across the whole width
            close(figure.top(), content.top(), 0.5);
            close(figure.center().x, content.center().x, 0.5);
            assert!(column.top() >= figure.bottom() - 0.5, "{typ:?}");
            close(column.width(), content.width(), 0.5);
            // (the Advanced section's own rows are elsewhere)
            let rows: Vec<_> = m.fields.iter().filter(|row| column.expand(0.5).contains_rect(**row)).collect();
            for row in &rows {
                close(row.left(), column.left(), 0.5);
                close(row.right(), column.right(), 0.5);
                assert!(!row.intersects(figure));
            }
            for pair in rows.windows(2) {
                close(pair[1].top() - pair[0].bottom(), Tokens::get().space_6, 0.5);
            }
        }
    }
}

#[test]
fn weld_panel_widgets_do_not_overlap_or_escape_the_card() {
    for typ in [WeldType::Fillet, WeldType::Butt, WeldType::Spot, WeldType::Plug, WeldType::Stud, WeldType::Surfacing, WeldType::Seam] {
        let ctx = context();
        let mut state = WeldPanelState::specimen(typ, true);
        let (_, m) = render(&ctx, &mut state, false, vec![]);
        let card = m.card.expect("card");
        for (index, widget) in m.widgets.iter().enumerate() {
            assert!(card.expand(0.5).contains_rect(*widget), "{typ:?}: {widget:?} outside {card:?}");
            for other in m.widgets.iter().skip(index + 1) {
                assert!(!widget.shrink(0.5).intersects(other.shrink(0.5)), "{typ:?}: {widget:?} overlaps {other:?}");
            }
        }
    }
}

#[test]
fn weld_panel_spot_leaves_out_the_sections_it_does_not_use() {
    let ctx = context();
    let mut state = WeldPanelState::specimen(WeldType::Spot, false);
    let (_, m) = render(&ctx, &mut state, false, vec![]);
    // a spot has no finish to choose and nothing under Advanced
    let keys: Vec<_> = m.sections.iter().map(|(key, _)| *key).collect();
    assert!(!keys.contains(&"face") && !keys.contains(&"advanced"), "{keys:?}");
}

/// W34: a weld over a contact area takes its whole size from the parts: only its type, picks and process
/// are asked for, and its symbol is the process in the tail.
#[test]
fn weld_panel_contact_surface_asks_for_picks_and_process_only() {
    let mut state = WeldPanelState::specimen(WeldType::Interface, true);
    // (a specimen has its type from the start; picked in the panel the type brings its process)
    state.process = "42".into();
    assert!(state.size_letters().is_empty() && !state.extent_built() && !state.blends() && !state.weld_type.floats());
    let symbol = symbol::record(&state).unwrap();
    assert_eq!((symbol.arrow_side, symbol.other_side, symbol.tail.as_deref()), (None, None, Some("42")));
    let (_, m) = render(&context(), &mut state, false, vec![]);
    let keys: Vec<_> = m.sections.iter().map(|(key, _)| *key).collect();
    assert!(["type", "where", "process"].iter().all(|key| keys.contains(key)), "{keys:?}");
    assert!(!["size", "face", "length", "passes", "look", "advanced"].iter().any(|key| keys.contains(key)), "{keys:?}");
}

#[test]
fn weld_panel_type_popup_keeps_card_height() {
    let ctx = context();
    let mut state = WeldPanelState::specimen(WeldType::Fillet, false);
    let (_, first) = render(&ctx, &mut state, false, vec![]);
    state.type_picker_open = true;
    let (_, open) = render(&ctx, &mut state, false, vec![]);
    close(first.card.expect("card").height(), open.card.expect("card").height(), 0.5);
    assert!(state.type_picker_open);
}

#[test]
fn weld_panel_all_types_and_notices_paint_in_both_themes() {
    for dark in [false, true] {
        for info in TYPES {
            let ctx = context();
            let mut state = WeldPanelState::specimen(info.weld_type, true);
            state.notices = WeldNotice::all_samples();
            let (_, m) = render(&ctx, &mut state, dark, vec![]);
            close(m.card.expect("card").width(), 344.0, 0.5);
            assert!(m.card.expect("card").is_finite());
        }
    }
}

fn click(ctx: &Context, state: &mut WeldPanelState, at: Pos2) -> WeldPanelEvent {
    render(
        ctx,
        state,
        false,
        vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }],
    );
    render(ctx, state, false, vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]).0
}

#[test]
fn weld_panel_actions_and_type_selection_emit_events_without_commands() {
    let ctx = context();
    let mut state = WeldPanelState::specimen(WeldType::Fillet, false);
    let (_, m) = render(&ctx, &mut state, false, vec![]);
    let symbol = m.define.expect("Define symbol").center();
    assert_eq!(click(&ctx, &mut state, symbol), WeldPanelEvent::DefineSymbol);
    let cancel = m.cancel.expect("Cancel").center();
    assert_eq!(click(&ctx, &mut state, cancel), WeldPanelEvent::Cancel);
    let done = m.ok.expect("OK").center();
    assert_eq!(click(&ctx, &mut state, done), WeldPanelEvent::Done);
    let groove = m.type_choices[1].button.center();
    assert_eq!(click(&ctx, &mut state, groove), WeldPanelEvent::TypePicked(WeldType::Butt));
    assert_eq!(state.weld_type, WeldType::Butt);
    assert_eq!(state.size.a, "3.0");
    assert_eq!(state.picks.line.len(), 2);
}

#[test]
fn weld_panel_type_table_covers_the_board_and_has_registered_icons() {
    crate::i18n::install();
    assert_eq!(TYPES.len(), 10);
    assert_eq!(TYPES.iter().map(|info| info.label.trim_start_matches("ui.weld.type.")).collect::<Vec<_>>(), solidcraft_engine::doc::weld::TYPES);
    assert_eq!(TYPES.iter().filter(|info| info.visible).count(), 4);
    assert_eq!(TYPES.iter().filter(|info| info.look_tbd).count(), 0);
    for info in TYPES {
        assert_eq!(info.weld_type.info().icon, info.icon);
        assert_ne!(tr(info.label), info.label);
        assert_ne!(crate::icon_svg::resolve(info.icon).master, crate::icon_svg::PLACEHOLDER);
    }
}

#[test]
fn weld_panel_notice_buttons_emit_the_original_notice_index() {
    let ctx = context();
    let mut state = WeldPanelState::specimen(WeldType::Fillet, false);
    state.notices = WeldNotice::all_samples();
    let (_, m) = render(&ctx, &mut state, false, vec![]);
    let fit = m.notice_actions.iter().find(|(index, _)| *index == 1).expect("fit button").1.center();
    let lost = m.notice_actions.iter().find(|(index, _)| *index == 5).expect("lost reference button").1.center();
    assert_eq!(click(&ctx, &mut state, fit), WeldPanelEvent::UseFit(1));
    assert_eq!(click(&ctx, &mut state, lost), WeldPanelEvent::PickAgain(5));
    assert_eq!(state.size.a, "3.0", "only a future engine adapter applies a suggested fit");
}

#[test]
fn weld_panel_new_bead_and_advanced_keep_the_local_edits() {
    let ctx = context();
    let mut state = WeldPanelState::specimen(WeldType::Fillet, false);
    state.size.a = "plate_thickness / 2".into();
    let (_, m) = render(&ctx, &mut state, false, vec![]);
    assert_eq!(
        click(&ctx, &mut state, m.apply.expect("New weld bead keeps the dialog:apply target in the left slot").center()),
        WeldPanelEvent::NewBead
    );
    click(&ctx, &mut state, section(&m, "advanced").center());
    assert!(state.advanced_open);
    let (_, advanced) = render(&ctx, &mut state, false, vec![]);
    assert_eq!(advanced.fields.len(), 1);
    assert_eq!(state.size.a, "plate_thickness / 2");
}

#[test]
fn weld_panel_advanced_header_is_frameless_and_stays_inside_the_card() {
    fn inspect(shape: &egui::Shape, card: Rect, row: Rect, clip: Rect, bounds: &mut Rect, text: &mut Vec<(String, Rect)>) {
        if let egui::Shape::Vec(shapes) = shape {
            for shape in shapes {
                inspect(shape, card, row, clip, bounds, text);
            }
            return;
        }
        // The shared floating container intentionally casts its themed shadow outside
        // the card. Only that exact shadow is excluded from the surface/content bounds.
        let t = Tokens::get();
        if matches!(shape, egui::Shape::Rect(r) if *r == t.shell_shadow().as_shape(card, t.radius_xl)) {
            return;
        }
        if matches!(shape, egui::Shape::Text(label) if label.galley.num_vertices == 0) {
            return;
        }
        let painted = shape.visual_bounding_rect().intersect(clip);
        if painted.is_positive() {
            assert!(card.expand(0.5).contains_rect(painted), "paint {painted:?} escapes card {card:?}: {shape:?}");
            *bounds = bounds.union(painted);
        }
        if let egui::Shape::Rect(frame) = shape {
            assert!(!row.contains(frame.rect.center()), "Advanced must not paint a rectangular button surface: {frame:?}");
        }
        if let egui::Shape::Text(label) = shape {
            let rect = label.galley.rect.translate(label.pos.to_vec2());
            if row.contains(rect.center()) {
                assert!(row.contains_rect(rect));
                text.push((label.galley.job.text.clone(), rect));
            }
        }
    }

    for dark in [false, true] {
        for open in [false, true] {
            let ctx = context();
            solidcraft_theme::set_dark(dark);
            solidcraft_theme::apply(&ctx);
            let mut state = WeldPanelState::specimen(WeldType::Fillet, open);
            let mut measured = None;
            let mut output =
                ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100.0, 3600.0))), ..Default::default() }, |ui| {
                    ui.set_width(344.0);
                    measured = Some(sections::show_measured(ui, &mut state, &Tokens::get()).1);
                });
            output.textures_delta.clear();
            let m = measured.expect("card");
            let card = m.card.expect("card rect");
            // the Advanced section's disclosure row (the section's caption is above it)
            let row = crate::scenario::rect_of("weld:advanced").expect("Advanced row");
            let mut bounds = Rect::NOTHING;
            let mut text = Vec::new();
            for shape in &output.shapes {
                inspect(&shape.shape, card, row, shape.clip_rect, &mut bounds, &mut text);
            }
            assert_eq!(text.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), ["Penetration, shape per half"]);
            close(row.height(), 36.0, 0.5);
            println!("dark={dark}, open={open}: card {card:?}, painted {bounds:?}, Advanced {row:?}, text {text:?}");
        }
    }
}

#[test]
fn weld_panel_whole_advanced_row_toggles_from_either_state() {
    for open in [false, true] {
        // Include the leading padding, chevron, title, hint and trailing padding.
        for offset in [2.0_f32, 20.0, 60.0, 180.0, 300.0] {
            let ctx = context();
            let mut state = WeldPanelState::specimen(WeldType::Fillet, open);
            render(&ctx, &mut state, false, vec![]);
            let row = crate::scenario::rect_of("weld:advanced").expect("Advanced row");
            click(&ctx, &mut state, egui::pos2(row.left() + offset.min(row.width() - 2.0), row.center().y));
            assert_eq!(state.advanced_open, !open, "click {offset} in open={open} header");
        }
    }
}

#[test]
fn weld_panel_type_labels_have_their_own_two_line_slot_in_both_themes() {
    for dark in [false, true] {
        let ctx = context();
        let mut state = WeldPanelState::specimen(WeldType::Fillet, false);
        let (_, m) = render(&ctx, &mut state, dark, vec![]);
        assert_eq!(m.type_choices.len(), 4);
        for choice in &m.type_choices {
            close(choice.button.height(), 66.0, 0.5);
            close(choice.icon.width(), 24.0, 0.5);
            close(choice.icon.height(), 24.0, 0.5);
            close(choice.icon.top() - choice.button.top(), 8.0, 0.5);
            assert!(choice.label.top() >= choice.icon.bottom() + 2.0 - 0.5);
            assert!(choice.button.contains_rect(choice.label));
            close(choice.label.center().x, choice.button.center().x, 0.5);
            assert!(choice.lines <= 2);
        }
        let groove = &m.type_choices[1];
        assert_eq!(groove.lines, 2, "exercise the actual wrapped Butt / groove caption");
        println!(
            "dark={dark}: type button {}, icon {}, text {} lines, gap {}",
            groove.button.height(),
            groove.icon.width(),
            groove.lines,
            groove.label.top() - groove.icon.bottom()
        );
    }
}

#[test]
fn weld_panel_horizontal_host_keeps_width_and_vertical_section_order() {
    for dark in [false, true] {
        let ctx = context();
        let mut state = WeldPanelState::specimen(WeldType::Fillet, false);
        let (_, baseline) = render(&ctx, &mut state, dark, vec![]);
        let mut cards = Vec::new();
        let mut output =
            ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 3600.0))), ..Default::default() }, |ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                ui.horizontal_top(|ui| {
                    for index in 0..4 {
                        ui.push_id(index, |ui| cards.push(sections::show_measured(ui, &mut state, &Tokens::get()).1));
                    }
                });
            });
        output.textures_delta.clear();
        assert_eq!(cards.len(), 4);
        for card in &cards {
            close(card.card.expect("card").width(), 344.0, 0.5);
            close(card.card.expect("card").height(), baseline.card.expect("baseline").height(), 0.5);
            assert_eq!(
                card.sections.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
                baseline.sections.iter().map(|(key, _)| *key).collect::<Vec<_>>()
            );
            // Advanced is its own section between the finish and the process, as in the vertical host
            for pair in card.sections.windows(2) {
                close(pair[0].1.bottom(), pair[1].1.top(), 0.5);
            }
        }
        for pair in cards.windows(2) {
            close(pair[1].card.expect("next").left() - pair[0].card.expect("previous").right(), 16.0, 0.5);
        }
        println!(
            "dark={dark}: four horizontal cards, width {}, height {}, same section order",
            cards[0].card.expect("card").width(),
            cards[0].card.expect("card").height()
        );
    }
}

fn symbol_frame(state: &WeldPanelState, dark: bool) -> (bool, Rect, Vec<egui::Shape>, Vec<String>) {
    let ctx = context();
    solidcraft_theme::set_dark(dark);
    solidcraft_theme::apply(&ctx);
    // The pinned symbol row is wide: the symbol keeps one scale and is centred in it.
    let rect =
        Rect::from_min_size(egui::pos2(20.0, 20.0), vec2(320.0, sections::chrome::symbol_band_height(&Tokens::get()) - 2.0 * Tokens::get().space_8));
    let mut defined = false;
    let mut expected_labels = Vec::new();
    let mut output = ctx.run_ui(RawInput::default(), |ui| {
        let t = Tokens::get();
        if let Ok(record) = symbol::record(state) {
            expected_labels = symbol::drawing(ui, &record, state, &t).expect("valid symbol").text.into_iter().map(|text| text.text).collect();
        }
        defined = symbol::paint(ui, rect, state, &t);
    });
    output.textures_delta.clear();
    let shapes = output.shapes.into_iter().map(|shape| shape.shape).filter(|shape| shape.visual_bounding_rect().is_positive()).collect();
    (defined, rect, shapes, expected_labels)
}

#[test]
fn weld_panel_left_new_bead_button_fits_narrow_cards_in_both_themes() {
    assert!(!solidcraft_look::icons::SET.resolve("weld_new_bead").placeholder);
    for dark in [false, true] {
        for width in [344.0, 240.0, 180.0] {
            let ctx = context();
            solidcraft_theme::set_dark(dark);
            solidcraft_theme::apply(&ctx);
            let mut state = WeldPanelState::default();
            let mut measured = None;
            let mut output = ctx.run_ui(RawInput::default(), |ui| {
                ui.set_width(width);
                measured = Some(sections::show_contents_measured(ui, &mut state, &Tokens::get(), 700.0, |_| {}).1);
            });
            output.textures_delta.clear();
            let m = measured.unwrap();
            let footer = m.footer.unwrap();
            let apply = m.apply.unwrap();
            let cancel = m.cancel.unwrap();
            let ok = m.ok.unwrap();
            assert!(footer.contains_rect(apply) && footer.contains_rect(cancel) && footer.contains_rect(ok), "dark={dark}, width={width}");
            close(apply.left(), footer.left() + Tokens::get().space_12, 0.5);
            assert!(apply.right() <= cancel.left() && cancel.right() <= ok.left(), "dark={dark}, width={width}");
            assert_eq!(solidcraft_ui_registry::count_of("dialog:apply:enabled"), Some(1.0));
        }
    }
}

#[test]
fn weld_panel_700_point_card_pins_chrome_while_only_body_scrolls() {
    for dark in [false, true] {
        let ctx = context();
        solidcraft_theme::set_dark(dark);
        solidcraft_theme::apply(&ctx);
        let mut state = WeldPanelState::specimen(WeldType::Fillet, true);
        let mut frame = |events| {
            let mut measured = None;
            let mut output = ctx.run_ui(
                RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100.0, 900.0))), events, ..Default::default() },
                |ui| {
                    ui.set_width(344.0);
                    ui.set_max_height(700.0);
                    measured = Some(sections::show_measured(ui, &mut state, &Tokens::get()).1);
                },
            );
            output.textures_delta.clear();
            measured.expect("card")
        };
        let before = frame(vec![]);
        let body = before.body.expect("body viewport");
        frame(vec![
            Event::PointerMoved(body.center()),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                source: egui::MouseWheelSource::Unknown,
                delta: vec2(0.0, -400.0),
                modifiers: Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            },
        ]);
        // ScrollArea consumes the wheel after laying out its current content. Measure the
        // following frame, when the retained body offset has been applied to the sections.
        let after = frame(vec![]);
        let card = after.card.expect("card");
        let header = after.header.expect("header");
        let footer = after.footer.expect("footer");
        let preview = after.preview.expect("sticky preview");
        close(card.height(), 700.0, 0.5);
        close(header.top(), card.top() + 1.0, 0.5);
        assert_eq!(before.header, after.header);
        assert_eq!(before.footer, after.footer);
        assert!(section(&after, "type").top() < section(&before, "type").top(), "body scroll moved its content");
        close(footer.bottom(), card.bottom() - 1.0, 0.5);
        // Two pinned rows: the symbol row sits directly above the shared Cancel / OK bar.
        assert!(preview.bottom() <= footer.top() + 0.5 && preview.top() >= body.bottom() - 0.5);
        assert!(preview.width() > footer.width() * 0.8, "the symbol row is wide");
        assert!(body.bottom() <= preview.top());
        assert!(header.bottom() <= body.top());
        assert_eq!(after.define, after.preview);
        let apply = after.apply.expect("New weld bead button");
        assert!(footer.contains_rect(apply), "New weld bead stays in the pinned bottom bar");
        assert!(apply.right() <= after.cancel.expect("Cancel").left());
        let buttons = [after.cancel.expect("Cancel"), after.ok.expect("OK")];
        for button in buttons {
            assert!(footer.contains_rect(button));
            close(button.height(), Tokens::get().form_button_height, 0.5);
        }
        assert!(!buttons[0].intersects(buttons[1]));
        let buttons = [after.define.expect("Define symbol"), buttons[0], buttons[1]];
        // Compare the actual shared footer, rather than duplicating its width formula.
        let mut reference = None;
        let mut output = ctx.run_ui(RawInput::default(), |ui| {
            ui.set_width(342.0);
            crate::ui_kit::footer(ui, "OK", tr!("ui.weld.cancel"), true, crate::ui_kit::Footer::default());
            reference = Some((solidcraft_ui_registry::rect_of("dialog:cancel").unwrap(), solidcraft_ui_registry::rect_of("dialog:ok").unwrap()));
        });
        output.textures_delta.clear();
        let (cancel, ok) = reference.unwrap();
        assert_eq!(buttons[1].size(), cancel.size());
        assert_eq!(buttons[2].size(), ok.size());
        println!("dark={dark}: card {card:?}; header {header:?}; body {body:?}; preview {preview:?}; footer {footer:?}; buttons {buttons:?}");
    }
}

#[test]
fn weld_symbol_fillet_a3_paints_geometry_and_draw_labels_inside_preview_in_both_themes() {
    for dark in [false, true] {
        let state = WeldPanelState::default();
        let (defined, rect, shapes, expected_labels) = symbol_frame(&state, dark);
        assert!(defined);
        assert_eq!(expected_labels, ["a3", "135"]);
        assert!(shapes.iter().any(|shape| matches!(shape, egui::Shape::Path(_))));
        let labels: Vec<_> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(text) => Some(text.galley.job.text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(labels, expected_labels, "paint the exact text returned by Weld::draw");
        let bounds = shapes.iter().fold(Rect::NOTHING, |bounds, shape| {
            let painted = shape.visual_bounding_rect();
            assert!(rect.contains_rect(painted), "{painted:?} outside {rect:?}");
            bounds.union(painted)
        });
        close(bounds.center().x, rect.center().x, 0.5);
        close(bounds.center().y, rect.center().y, 0.5);
    }
}

#[test]
fn weld_symbol_is_drawn_for_every_type_and_groove_shape() {
    for info in TYPES {
        let mut state = WeldPanelState::default();
        state.pick_type(info.weld_type);
        let (defined, _, shapes, _) = symbol_frame(&state, false);
        assert!(defined, "{:?}", info.weld_type);
        assert!(shapes.iter().any(|shape| matches!(shape, egui::Shape::Path(_))), "{:?} paints its lines", info.weld_type);
    }
    let mut state = WeldPanelState::default();
    state.pick_type(WeldType::Butt);
    for groove in 0..solidcraft_engine::doc::weld::GROOVES.len() {
        state.groove = groove;
        assert!(symbol::record(&state).is_ok(), "groove {groove}");
        assert!(symbol_frame(&state, false).0, "groove {groove}");
    }
}

#[test]
fn weld_symbol_tail_follows_every_tail_field_and_aws_shows_a_throat_as_its_leg() {
    let mut state = WeldPanelState {
        process: "135".into(),
        quality: "ISO 5817-C".into(),
        position: "PA".into(),
        filler: "G 3Si1".into(),
        wps: "12".into(),
        tail_text: "site".into(),
        ..WeldPanelState::default()
    };
    assert_eq!(symbol::record(&state).expect("record").tail.as_deref(), Some("135/ISO 5817-C/PA/G 3Si1/WPS 12/site"));
    // a fillet sized by its throat is still drawn in full under AWS A2.4, by its leg
    state.symbol_standard = "aws_a2_4_2020".into();
    state.size_by_leg = false;
    state.size.a = "3".into();
    let (defined, _, _, labels) = symbol_frame(&state, false);
    assert!(defined);
    assert!(labels.iter().any(|label| label == "4.2"), "{labels:?}");
}

/// W550: the tail on one line by default; with its items below each other, one a line, ISO with a `/` after
/// each but the last (ISO 2553:2019 Figure 6 a), AWS without, all inside the panel's box. The tail saved
/// stays one line, and a weld that is as its design has it saves no choice of its own.
#[test]
fn weld_symbol_tail_items_stand_below_each_other_inside_the_box_w550() {
    let mut state = WeldPanelState {
        process: "135".into(),
        quality: "ISO 5817-C".into(),
        position: "PA".into(),
        filler: "G 3Si1".into(),
        wps: "12/3".into(),
        tail_text: "site".into(),
        ..WeldPanelState::default()
    };
    let one_line = "135/ISO 5817-C/PA/G 3Si1/WPS 12/3/site";
    assert_eq!(symbol_frame(&state, false).3, ["a3", one_line]);
    symbol::set_tail_lines(&mut state, true);
    // (a throat of 3 is a leg of 3 x 1.414 = 4.2 under AWS)
    for (standard, size, between) in [("iso2553_2019_a", "a3", "/"), ("iso2553_2019_b", "a3", "/"), ("aws_a2_4_2020", "4.2", "")] {
        state.symbol_standard = standard.into();
        let (defined, rect, shapes, labels) = symbol_frame(&state, false);
        assert!(defined, "{standard}");
        let mut want = vec![size.to_owned()];
        want.extend(["135", "ISO 5817-C", "PA", "G 3Si1", "WPS 12/3"].map(|item| format!("{item}{between}")));
        want.push("site".to_owned());
        assert_eq!(labels, want, "{standard}");
        assert!(shapes.iter().all(|shape| rect.contains_rect(shape.visual_bounding_rect())), "{standard}: inside the box");
    }
    assert_eq!(symbol::record(&state).expect("record").tail.as_deref(), Some(one_line));
    symbol::set_tail_lines(&mut state, false);
    assert_eq!(state.symbol_look.tail_lines, None, "off saves nothing");
    state.design_tail_lines = true;
    assert!(symbol::tail_lines(&state), "as the design has it");
    symbol::set_tail_lines(&mut state, false);
    assert_eq!((symbol::tail_lines(&state), state.symbol_look.tail_lines), (false, Some(false)));
}

/// W688: the treatment and the testing note are one folded row, which says what is set, until it is opened.
#[test]
fn the_treatment_and_testing_note_are_folded_until_opened_w688() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Accessory, Element, Field};
    /// What the folded row says, and the rows' ids.
    #[derive(Default)]
    struct Host(String, Vec<String>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                self.1.push(field.id.into());
                if let Element::Accessory(Accessory::Disclosure { label, .. }) = field.element {
                    self.0 = label.into();
                }
            }
        }
    }
    crate::i18n::install();
    let boxes = ["weld_preheat", "weld_interpass", "weld_pwht", "weld_low_hydrogen", "weld_test_note"];
    let mut state = WeldPanelState::default();
    let drawn = |state: &mut WeldPanelState| {
        let mut host = Host::default();
        super::sections::symbol_form::tail_block(&mut host, state);
        (host.0, boxes.map(|id| host.1.iter().any(|own| own == id)))
    };
    assert_eq!(drawn(&mut state), (tr!("ui.weld.data.none").to_owned(), [false; 5]));
    (state.preheat, state.interpass, state.low_hydrogen, state.ndt_note) = ("min 100 °C".into(), "max 250 °C".into(), true, "at random".into());
    assert_eq!(
        drawn(&mut state),
        ("Pre-heat: min 100 °C · Interpass temperature: max 250 °C · Testing note: at random · Low hydrogen".to_owned(), [false; 5])
    );
    state.data_open = true;
    assert_eq!(drawn(&mut state).1, [true; 5]);
    // a text pasted with a line break stays one line, within the 64 UTF-8 bytes the design takes
    state.preheat = format!("a\n{}", "b".repeat(80));
    state.interpass = format!("{}°C", "c".repeat(63));
    drawn(&mut state);
    assert_eq!(state.preheat, format!("a {}", "b".repeat(62)));
    assert_eq!(state.interpass, "c".repeat(63));
    // a spot weld by 21 has no consumable: low hydrogen is there only to be taken off
    (state.weld_type, state.process) = (WeldType::Spot, "21".into());
    assert_eq!(drawn(&mut state).1, [true; 5]);
    state.low_hydrogen = false;
    assert_eq!(drawn(&mut state).1, [true, true, true, false, true]);
}

/// W550: "Items below each other" is offered for a tail of two items or more alone, a size typed or not.
#[test]
fn tail_items_below_each_other_is_offered_for_two_or_more_w550() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::Field;
    /// Whether the switch was there.
    struct Host(bool);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            self.0 |= fields.iter().any(|field| field.id == "symbol_tail_lines");
        }
    }
    crate::i18n::install();
    for (process, note, size, offered) in
        [("135", "", "3", false), ("", "", "3", false), ("135", "site", "3", true), ("135", "site", "", true), ("135", "", "", false)]
    {
        let mut state = WeldPanelState { process: process.into(), tail_text: note.into(), ..WeldPanelState::default() };
        state.size.a = size.into();
        let mut host = Host(false);
        super::sections::symbol_form::tail_block(&mut host, &mut state);
        assert_eq!(host.0, offered, "`{process}`, `{note}`, size `{size}`");
    }
}

/// W71: the extent of the table's row picked is suggested with its edition, and goes on the weld by a click alone. EXC3
/// asks 10 % of a fillet over 12 mm; a design with no class is asked for one. Rows (with "Not set"): 4 for a fillet, 7 for
/// a butt weld, 6 where it does not go through; for a spot weld no row, only the methods to plan by hand (N6).
#[test]
fn the_testing_extent_is_suggested_for_the_row_picked_and_planned_by_a_click_w71() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Element, Field};
    use solidcraft_engine::doc::weld::ExecutionClass;
    /// The row picked, the button clicked, the fields there, the rows offered and what the extent's hint says.
    #[derive(Default)]
    struct Host(Option<usize>, &'static str, Vec<String>, usize, String);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                self.2.push(field.id.to_string());
                match field.element {
                    Element::Choice { selected, options, .. } if field.id == "testing_row" => {
                        self.3 = options.len();
                        *selected = self.0.unwrap_or(*selected);
                    }
                    Element::Action { clicked, .. } => *clicked = field.id == self.1,
                    Element::Hint(said) if field.id == "testing_extent" => self.4 = said.to_owned(),
                    _ => {}
                }
            }
        }
    }
    crate::i18n::install();
    let shown = |state: &mut WeldPanelState, row, click| {
        let mut host = Host { 0: row, 1: click, ..Host::default() };
        state.testing_group(&mut host);
        host
    };
    let mut state = WeldPanelState::default();
    let host = shown(&mut state, None, "");
    assert!(host.2.iter().any(|id| id == "testing_class") && host.3 == 4 && host.4.is_empty(), "{:?}", host.2);
    state.testing.class = Some(ExecutionClass::Exc3);
    let host = shown(&mut state, Some(1), "");
    assert!(host.4.contains("10 %") && host.4.contains("BS EN 1090-2:2008+A1:2011"), "{}", host.4);
    assert!(!host.2.iter().any(|id| id == "testing_class") && state.ndt_methods.is_empty(), "suggested, not planned");
    shown(&mut state, None, "testing_plan_MT");
    assert_eq!(state.ndt_methods.iter().map(|(method, percent)| (method.as_str(), *percent)).collect::<Vec<_>>(), [("MT", 10.0)]);
    shown(&mut state, None, "testing_clear");
    assert!(state.ndt_methods.is_empty());
    state.weld_type = WeldType::Butt;
    assert_eq!(shown(&mut state, None, "").3, 7);
    state.partial_penetration = true;
    assert_eq!(shown(&mut state, None, "").3, 6);
    state.weld_type = WeldType::Spot;
    let ids = shown(&mut state, None, "").2;
    assert!(ids.iter().any(|id| id == "testing_method") && !ids.iter().any(|id| id == "testing_row"), "{ids:?}");
}

#[test]
fn weld_symbol_invalid_sizes_paint_basic_geometry_without_panicking() {
    for typ in [WeldType::Fillet, WeldType::Butt] {
        for value in ["", "0", "-3", "NaN", "inf", "100001", "0.0000001", "plate / 2"] {
            if typ == WeldType::Butt && value.is_empty() {
                continue;
            } // Full penetration is valid.
            let mut state = WeldPanelState { weld_type: typ, partial_penetration: typ == WeldType::Butt, ..Default::default() };
            state.size.a = value.into();
            state.size.s = value.into();
            let (defined, rect, shapes, labels) = symbol_frame(&state, false);
            assert!(!defined, "{typ:?} size {value}");
            assert!(labels.is_empty());
            assert!(shapes.iter().any(
                |shape| matches!(shape, egui::Shape::Path(path) if path.stroke.color == egui::epaint::ColorMode::Solid(Tokens::get().form_dim))
            ));
            assert!(shapes.iter().all(|shape| rect.contains_rect(shape.visual_bounding_rect())));
        }
    }
}

/// A bend in the arrow line is offered where the standard leaves it free, and on a butt joint's groove only where one
/// plate is cut (ISO 2553:2019 4.6.3); set as the design has it, the weld saves nothing.
#[test]
fn a_bent_arrow_line_is_offered_only_where_it_says_nothing_wrong() {
    for kind in [WeldType::Fillet, WeldType::Spot, WeldType::Edge] {
        assert!(symbol::may_jog(&WeldPanelState { weld_type: kind, ..Default::default() }), "{kind:?}");
    }
    let groove = |name: &str| solidcraft_engine::doc::weld::ALL_GROOVES.iter().position(|g| *g == name).unwrap();
    for (name, offered) in [("bevel", true), ("j", true), ("k", true), ("v", false), ("square", false), ("u", false)] {
        let mut state = WeldPanelState { weld_type: WeldType::Butt, groove: groove(name), ..Default::default() };
        assert_eq!(symbol::may_jog(&state), offered, "{name}");
        state.t_one_face = true;
        assert!(!symbol::may_jog(&state), "{name} on a T");
    }
    let mut state = WeldPanelState::default();
    assert!(!symbol::jogged(&state), "straight unless asked");
    symbol::set_jogged(&mut state, true);
    assert_eq!((symbol::jogged(&state), state.symbol_look.jogged), (true, Some(true)));
    state.design_look.jogged = Some(true);
    symbol::set_jogged(&mut state, true);
    assert_eq!((symbol::jogged(&state), state.symbol_look.jogged), (true, None), "as the design has it");
    symbol::set_jogged(&mut state, false);
    assert_eq!((symbol::jogged(&state), state.symbol_look.jogged), (false, Some(false)));
}

#[test]
fn weld_symbol_flipped_side_moves_the_weld_to_the_other_side_of_the_line() {
    let mut state = WeldPanelState::specimen(WeldType::Fillet, false);
    state.side = 1;
    let record = symbol::record(&state).expect("record");
    assert!(record.arrow_side.is_none() && record.other_side.is_some());
    state.side = 0;
    let record = symbol::record(&state).expect("record");
    assert!(record.arrow_side.is_some() && record.other_side.is_none());
}

#[test]
fn weld_symbol_other_side_takes_a_weld_of_its_own() {
    use solidcraft_feature_weld::symbol_drawing::{Kind, Size};
    let mut state = WeldPanelState::specimen(WeldType::Fillet, false);
    state.size.a = "5".into();
    state.both_sides = true;
    // ISO 2553:2019 5.5.1: each side's fillet sized on its own
    let mut other = state.clone();
    other.size.a = "3".into();
    state.other = Some(Box::new(other.clone()));
    let record = symbol::record(&state).expect("record");
    let size = |side: Option<&solidcraft_feature_weld::symbol_drawing::WeldSide>| side.and_then(|side| side.size);
    assert_eq!((size(record.arrow_side.as_ref()), size(record.other_side.as_ref())), (Some(Size::Throat(5.0)), Some(Size::Throat(3.0))));
    // ISO 2553:2019 Table 2 No. 4: a bevel on one side, a fillet on the other
    other.pick_type(WeldType::Butt);
    other.groove = 2;
    state.other = Some(Box::new(other));
    let record = symbol::record(&state).expect("record");
    assert_eq!((record.arrow_side.map(|side| side.kind), record.other_side.map(|side| side.kind)), (Some(Kind::Fillet), Some(Kind::SingleBevelButt)));
    // the same weld on both sides again
    state.other = None;
    let record = symbol::record(&state).expect("record");
    assert_eq!(record.arrow_side, record.other_side);
}

#[test]
fn weld_symbol_record_maps_size_contour_sides_flags_and_process() {
    use solidcraft_feature_weld::symbol_drawing::{Contour, Kind, Size};
    crate::i18n::install();
    let mut state = WeldPanelState {
        size_by_leg: true,
        both_sides: true,
        all_around: true,
        field_weld: true,
        face: Face::Flat,
        process: "141".into(),
        ..Default::default()
    };
    let record = symbol::record(&state).expect("valid fillet");
    let side = record.arrow_side.as_ref().expect("arrow side");
    assert_eq!(side.kind, Kind::Fillet);
    assert_eq!(side.size, Some(Size::Leg(4.2)));
    assert_eq!(side.contour, Some(Contour::Flush));
    assert_eq!(record.arrow_side, record.other_side);
    assert!(record.all_round && record.field);
    assert_eq!(record.tail.as_deref(), Some("141"));
    state.weld_type = WeldType::Butt;
    state.size.s = "2.50".into();
    state.partial_penetration = true;
    state.face = Face::Concave;
    state.process = "135".into();
    let record = symbol::record(&state).expect("valid butt");
    let side = record.arrow_side.expect("arrow side");
    assert_eq!(side.kind, Kind::SingleVButt);
    assert_eq!(side.size, Some(Size::ButtPenetration(2.5)));
    assert_eq!(side.contour, Some(Contour::Concave));
    assert_eq!(record.tail.as_deref(), Some("135"));
    let (defined, _, _, labels) = symbol_frame(&state, false);
    assert!(defined);
    assert_eq!(labels, ["2.5", "2.5", "135"]);
}

#[test]
fn weld_symbol_strip_has_iso_a_identification_line_and_arrow() {
    let (defined, _, shapes, _) = symbol_frame(&WeldPanelState::default(), false);
    assert!(defined);
    assert!(shapes.iter().any(|shape| matches!(shape, egui::Shape::LineSegment { .. })), "ISO A identification dashes");
    let filled = shapes.iter().filter(|shape| matches!(shape, egui::Shape::Path(path) if path.fill != egui::Color32::TRANSPARENT)).count();
    assert!(filled >= 1, "the arrow head is a filled triangle");
}
#[test]
fn weld_type_switching_keeps_independent_dimensions_and_processes() {
    let mut state = WeldPanelState::default();
    state.pick_type(WeldType::Plug);
    state.size.h = "plug_depth".into();
    state.process = "111".into();
    state.pick_type(WeldType::Butt);
    assert_eq!(state.size.h, SizeValues::default().h);
    state.size.h = "plate_thickness".into();
    state.pick_type(WeldType::Plug);
    assert_eq!(state.size.h, "plug_depth");
    assert_eq!(state.process, "111");
    state.pick_type(WeldType::Butt);
    assert_eq!(state.size.h, "plate_thickness");
}

#[test]
fn weld_panel_type_defaults_and_filtered_process_tables() {
    crate::i18n::install();
    use sections::look::numbers;
    let expected = [
        (WeldType::Fillet, Face::Standard, "135", vec!["111", "114", "121", "131", "135", "136", "138", "141", "15", "311", "51", "52"]),
        (
            WeldType::Butt,
            Face::Standard,
            "135",
            vec![
                "111", "114", "121", "131", "135", "136", "138", "141", "15", "311", "51", "52", "42", "43", "185", "24", "25", "45", "47", "48",
                "71", "72",
            ],
        ),
        (WeldType::Edge, Face::Flat, "141", vec!["141", "131", "135", "311", "15", "52"]),
        (WeldType::Plug, Face::Standard, "135", vec!["111", "131", "135", "141"]),
        (WeldType::Spot, Face::Standard, "21", vec!["21", "23", "52", "51", "41", "135", "141"]),
        (WeldType::Seam, Face::Standard, "22", vec!["22", "52", "51", "41", "43", "135", "141"]),
        (WeldType::Stud, Face::Standard, "78", vec!["78"]),
        (WeldType::Surfacing, Face::Standard, "135", vec!["111", "114", "121", "131", "135", "136", "138", "141", "15", "52", "441"]),
        (WeldType::Tack, Face::Standard, "135", vec!["111", "131", "135", "141"]),
        (WeldType::Interface, Face::Standard, "42", vec!["24", "25", "42", "425", "45", "451", "47", "48", "185", "441", "442", "493"]),
    ];
    let mut state = WeldPanelState::default();
    for (typ, face, process, offered) in expected {
        state.pick_type(typ);
        assert_eq!(state.face, face);
        assert_eq!(state.process, process);
        assert_eq!(numbers(typ), offered);
        // every process offered has a name
        assert_eq!(sections::look::named(typ).len(), offered.len());
        assert!(sections::look::named(typ).iter().all(|(_, name)| !name.starts_with("ui.")));
        assert_ne!(tr(&format!("{}.desc", typ.info().label)), format!("{}.desc", typ.info().label));
    }
    state.pick_type(WeldType::Tack);
    state.tack_mode = 2;
    assert_eq!(state.where_kind(), WhereKind::Point);
    state.tack_mode = 0;
    assert_eq!(state.where_kind(), WhereKind::Line);
    assert!(state.density.is_empty());
    assert!(state.overlap.is_empty());
    assert_eq!(
        TYPES.iter().filter(|info| info.visible).map(|info| info.weld_type).collect::<Vec<_>>(),
        [WeldType::Fillet, WeldType::Butt, WeldType::Spot, WeldType::Tack]
    );
}

#[test]
fn weld_symbol_full_penetration_keeps_contour_side_and_tail() {
    use solidcraft_feature_weld::symbol_drawing::{Contour, Kind};
    let mut state = WeldPanelState::default();
    state.pick_type(WeldType::Butt);
    state.side = 1;
    let record = symbol::record(&state).unwrap();
    assert!(record.arrow_side.is_none());
    let side = record.other_side.unwrap();
    assert_eq!(side.kind, Kind::SingleVButt);
    assert_eq!(side.size, None);
    // Standard (no surface finish given) is the default face: no contour on the symbol.
    assert_eq!(side.contour, None);
    state.face = Face::Flat;
    assert_eq!(symbol::record(&state).unwrap().other_side.unwrap().contour, Some(Contour::Flush));
    // blended toes: ISO 2553:2019 Table 3 No. 4's own sign over the groove's face
    (state.face, state.blend_toes) = (Face::Convex, true);
    assert_eq!(symbol::record(&state).unwrap().other_side.unwrap().contour, Some(Contour::ToesBlended));
    state.blend_toes = false;
    assert_eq!(record.tail.as_deref(), Some("135"));
    state.pick_type(WeldType::Tack);
    // A tack weld is the ISO 2553 basic symbol: no elementary symbol on either side, "tack" in the tail.
    let tack = symbol::record(&state).unwrap();
    assert!(tack.arrow_side.is_none() && tack.other_side.is_none());
    assert!(tack.tail.as_deref().is_some_and(|tail| tail == "tack" || tail.contains("/tack")), "{:?}", tack.tail);
    // its lengths as the panel holds them follow "tack": l (e) by pitch, n × l by count
    (state.tack_mode, state.size.l, state.size.e, state.size.n) = (0, "10".into(), "40".into(), String::new());
    assert!(symbol::record(&state).unwrap().tail.is_some_and(|tail| tail.ends_with("tack 10 (30)")));
    (state.tack_mode, state.size.n) = (1, "5".into());
    assert!(symbol::record(&state).unwrap().tail.is_some_and(|tail| tail.ends_with("tack 5\u{d7}10")));
}

/// W426: a plug filled partly asks its depth of filling s, which goes on its symbol; full, it has none.
#[test]
fn a_plug_filled_partly_has_its_depth_in_the_panel_and_on_its_symbol() {
    use solidcraft_feature_weld::symbol_drawing::Size;
    let mut state = WeldPanelState::default();
    state.pick_type(WeldType::Plug);
    let size = |state: &WeldPanelState| symbol::record(state).unwrap().arrow_side.and_then(|side| side.size);
    assert!(!state.size_letters().contains(&"s"));
    assert_eq!(size(&state), None);
    state.partial_penetration = true;
    // (an empty box stands for the depth it is built with)
    assert_eq!(state.basic_size("s"), Some(3.0));
    assert_eq!(size(&state), Some(Size::Nominal(3.0)));
    state.size.s = "4".into();
    assert!(state.size_letters().contains(&"s"));
    assert_eq!(size(&state), Some(Size::Nominal(4.0)));
    // W583: drawn with the hole read from the parts; the symbol saved has the weld's own numbers alone
    state.plug_hole = Some((12.0, false, None));
    assert_eq!(size(&state), Some(Size::Nominal(4.0)));
    let drawn = symbol::drawn(&state).unwrap().arrow_side.unwrap().size;
    assert_eq!(drawn, Some(Size::Hole { wide_mm: 12.0, slot: false, depth_mm: Some(4.0) }));
}

/// W135: a hole filled shut is drawn with the basic symbol and words in the tail; the symbol saved
/// stays the plug's.
#[test]
fn a_hole_welded_shut_is_drawn_without_the_plug_s_sign_and_saved_with_it() {
    use solidcraft_feature_weld::symbol_drawing::Kind;
    let mut state = WeldPanelState::default();
    state.pick_type(WeldType::Plug);
    let saved = symbol::record(&state).unwrap();
    assert_eq!(saved.arrow_side.as_ref().map(|side| side.kind), Some(Kind::Plug));
    assert_eq!(symbol::drawn(&state).unwrap(), saved, "over a part: the plug");
    state.hole_shut = true;
    assert_eq!(symbol::record(&state).unwrap(), saved);
    let drawn = symbol::drawn(&state).unwrap();
    assert!(drawn.arrow_side.is_none() && drawn.other_side.is_none());
    assert!(drawn.tail.as_deref().is_some_and(|tail| tail.ends_with("hole welded shut")), "{:?}", drawn.tail);
}

#[test]
fn weld_symbol_spans_use_length_count_and_centre_pitch_only_when_supported() {
    let mut state = WeldPanelState {
        spans: true,
        span_count: "3".into(),
        span_length: "10".into(),
        span_by_gap: 0,
        span_pitch: "40".into(),
        ..Default::default()
    };
    let record = symbol::record(&state).unwrap();
    let side = record.arrow_side.unwrap();
    assert_eq!(side.length_mm, Some(10.));
    let spans = side.intermittent.unwrap();
    assert_eq!(spans.count, Some(3));
    assert_eq!(spans.pitch_mm, 40.);
    for (count, length, pitch) in [("1", "10", "40"), ("3", "10", "10"), ("3", "bad", "40")] {
        state.span_count = count.into();
        state.span_length = length.into();
        state.span_pitch = pitch.into();
        assert!(symbol::record(&state).unwrap().arrow_side.unwrap().intermittent.is_none());
    }
    // every weld laid in lengths writes them n × l (e), not only a fillet (ISO 2553:2019 5.3.2)
    (state.span_count, state.span_length, state.span_pitch, state.weld_type) = ("3".into(), "10".into(), "40".into(), WeldType::Butt);
    assert_eq!(symbol::record(&state).unwrap().arrow_side.unwrap().intermittent.and_then(|i| i.count), Some(3));
}

/// A size the preview made smaller is drawn in the symbol, a3 at 47 % as a1.4, while the box and the
/// symbol saved keep the size asked (AlexanderMech, 22 Dec).
#[test]
fn weld_symbol_shows_the_size_built_and_the_panel_the_size_asked() {
    use solidcraft_feature_weld::symbol_drawing::Size;
    let mut state = WeldPanelState::default();
    state.size.a = "3".into();
    state.built = std::sync::Arc::from([solidcraft_engine::doc::weld_build::WeldNotice::SizeReduced { share: 0.47 }]);
    let size = |symbol: solidcraft_feature_weld::symbol_drawing::Weld| symbol.arrow_side.unwrap().size;
    assert_eq!(size(symbol::drawn(&state).unwrap()), Some(Size::Throat(1.4)));
    assert_eq!(size(symbol::record(&state).unwrap()), Some(Size::Throat(3.0)));
    assert_eq!(state.size.a, "3");
}

/// W517: the greyed text of the boxes is what the symbol says under the sign set. An edge sign in place of
/// the fillet's keeps the weld's 3 lengths of 10 every 40 and cannot carry its throat.
#[test]
fn another_sign_greys_the_lengths_it_keeps_from_the_weld_w517() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Element, Field};
    use solidcraft_feature_weld::symbol_drawing::Kind;
    /// The greyed text of each box, by its name.
    #[derive(Default)]
    struct Host(std::collections::BTreeMap<String, String>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                if let Element::Text { placeholder, .. } = field.element {
                    self.0.insert(field.id.to_string(), placeholder.to_string());
                }
            }
        }
    }
    crate::i18n::install();
    let mut state = WeldPanelState {
        spans: true,
        span_count: "3".into(),
        span_length: "10".into(),
        span_by_gap: 0,
        span_pitch: "40".into(),
        ..Default::default()
    };
    state.by_hand.arrow_side.sign = Some(Some(Kind::Edge));
    let mut host = Host::default();
    super::sections::symbol_form::symbol_only_side(&mut host, &mut state, false);
    let grey = ["size_0", "length", "count", "pitch"].map(|what| host.0.get(&format!("symbol_only_arrow_{what}")).map(String::as_str));
    assert_eq!(grey, [Some("-"), Some("10"), Some("3"), Some("40")]);
    let side = symbol::drawn(&state).unwrap().arrow_side.unwrap();
    assert_eq!((side.kind, side.size, side.length_mm), (Kind::Edge, None, Some(10.0)), "as the symbol is drawn");
}

/// W596: All around is said to be a mark on the symbol only where no bead is built round the joint.
#[test]
fn all_around_is_called_a_mark_only_where_it_is_not_built_w596() {
    use WeldType::{Butt, Edge, Fillet, Seam, Tack};
    for (weld_type, mark) in [(Fillet, false), (Tack, false), (Edge, false), (Butt, true), (Seam, true)] {
        let state = WeldPanelState { weld_type, all_around: true, ..WeldPanelState::default() };
        let said = super::sections::symbol_form::not_built(&state);
        assert_eq!(said.iter().any(|said| said.starts_with("All around")), mark, "{weld_type:?}: {said:?}");
    }
}

/// W503 (w394): a5 typed for the symbol alone is on the symbol, told beside the a1.4 built, and the weld
/// keeps its a3; its box emptied, the symbol is as built. Another weld type starts as built.
#[test]
fn a_size_typed_for_the_symbol_alone_is_told_and_cleared_w503() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Element, Field};
    use solidcraft_feature_weld::symbol_drawing::Size;
    /// Types `1` in the box named `0`.
    struct Host(&'static str, &'static str, bool);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                if let Element::Text { value, .. } = field.element
                    && field.id == self.0
                {
                    (*value, self.2) = (self.1.to_owned(), true);
                }
            }
        }
    }
    crate::i18n::install();
    let mut state = WeldPanelState::default();
    state.size.a = "3".into();
    state.built = std::sync::Arc::from([solidcraft_engine::doc::weld_build::WeldNotice::SizeReduced { share: 0.47 }]);
    let typed = |state: &mut WeldPanelState, text: &'static str| {
        let mut host = Host("symbol_only_arrow_size_0", text, false);
        super::sections::symbol_form::symbol_only_side(&mut host, state, false);
        assert!(host.2, "the box is there");
        symbol::drawn(state).unwrap().arrow_side.unwrap().size
    };
    assert_eq!(typed(&mut state, "5"), Some(Size::Throat(5.0)));
    assert!(symbol::told(&state).is_some_and(|told| told.contains("a5") && told.contains("a1.4")));
    assert_eq!(state.size.a, "3");
    assert_eq!(typed(&mut state, "wide"), Some(Size::Throat(5.0)));
    assert!(symbol::by_hand_read(&state).is_err(), "Done refuses what cannot be read");
    assert_eq!(typed(&mut state, "-"), None, "left off the symbol");
    assert_eq!(typed(&mut state, ""), Some(Size::Throat(1.4)));
    assert!(state.by_hand.is_empty() && symbol::told(&state).is_none() && symbol::by_hand_read(&state).is_ok());
    typed(&mut state, "5");
    state.pick_type(WeldType::Edge);
    assert!(state.by_hand.is_empty());
}

/// Concave is greyed with the builder's reason on a butt weld whose seam has no groove (w451), and only there.
#[test]
fn concave_is_greyed_where_the_seam_has_nothing_to_hollow_out_w451() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Control, Element, Field};

    #[derive(Default)]
    struct Host(Option<(String, String)>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                if let Element::Control(Control::Icons { labels, off, .. }) = field.element
                    && field.id == "face_profile"
                {
                    self.0 = off.map(|(k, why)| (labels[k].to_owned(), why.to_owned()));
                }
            }
        }
    }

    crate::i18n::install();
    let greyed = |weld_type: WeldType, why: Option<&'static str>| {
        let mut state = WeldPanelState { weld_type, no_hollow: why, ..Default::default() };
        let mut host = Host::default();
        let _event = show_body(&mut host, &mut state);
        host.0
    };
    assert_eq!(greyed(WeldType::Butt, Some("no groove")), Some(("ui.weld.concave".to_owned(), "no groove".to_owned())));
    assert_eq!(greyed(WeldType::Butt, None), None);
    assert_eq!(greyed(WeldType::Fillet, Some("no groove")), None);
}

/// W25: the switch for a depth that changes along the joint shows on a partial butt weld whose builder can lay it, on
/// no other; a weld that has such depths keeps it, to take them off. With its first place cleared, which is the
/// weld's start, the symbol is drawn all the same.
#[test]
fn a_depth_along_the_joint_is_offered_where_it_can_be_laid_w025depths() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::Field;

    #[derive(Default)]
    struct Host(bool);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            self.0 |= fields.iter().any(|field| field.id == "depths");
        }
    }

    crate::i18n::install();
    let mut state = WeldPanelState { weld_type: WeldType::Butt, partial_penetration: true, path_length: Some(100.0), ..Default::default() };
    state.size.s = "6".into();
    let shown = |state: &mut WeldPanelState| {
        let mut host = Host::default();
        let _event = show_body(&mut host, state);
        host.0
    };
    assert!(!shown(&mut state));
    state.depth_may_change = true;
    assert!(shown(&mut state));
    state.depth_may_change = false;
    state.depths = vec![["".into(), "6".into()], ["60".into(), "3".into()]];
    assert!(shown(&mut state));
    let tail = symbol::record(&state).expect("the empty place is the start").tail;
    assert!(tail.is_some_and(|tail| tail.contains("see detail")));
}

/// W127: the all-around circle stays while From/To covers the whole path and goes when it is
/// shorter (ISO 2553:2019 4.5.2 a: the weld then does not end where it starts).
#[test]
fn weld_symbol_all_around_circle_goes_with_a_shorter_from_to() {
    let mut state = WeldPanelState { all_around: true, path_length: Some(100.0), ..Default::default() };
    let circle = |state: &WeldPanelState| symbol::record(state).unwrap().all_round;
    assert!(circle(&state));
    (state.extent, state.extent_start, state.extent_length) = (true, "0".into(), "100".into());
    assert!(circle(&state), "the whole path");
    state.extent_length = "40".into();
    assert!(!circle(&state), "40 of 100");
}

/// B9-U3: From/To ticked while the chain of a bent sheet's foot was still being built (38 + a quarter
/// turn at radius 4 + 38) takes the whole path once that is told; one typed shorter stays.
#[test]
fn weld_from_to_over_the_whole_path_follows_the_chain() {
    let mut state = WeldPanelState { extent: true, path_length: Some(38.0), ..Default::default() };
    state.cover_length(38.0, 38.0);
    let chain = 76.0 + 4.0 * std::f64::consts::FRAC_PI_2;
    state.path_told(Some(chain));
    assert_eq!((state.extent_start.as_str(), state.extent_length.as_str()), ("0", "82.283185"));
    state.extent_length = "20".into();
    state.path_told(Some(38.0));
    assert_eq!((state.path_length, state.extent_length.as_str()), (Some(38.0), "20"));
}

/// 6b: with no count typed, intermittent lengths are as many whole ones as fit along the path told
/// by the preview (within From/To); spaced by a gap, the pitch saved is the length plus the gap.
#[test]
fn weld_intermittent_count_fits_the_path_and_a_gap_gives_the_pitch() {
    let mut state = WeldPanelState { spans: true, span_length: "10".into(), span_by_gap: 0, span_pitch: "40".into(), ..Default::default() };
    assert_eq!(state.span_count_value(), None, "no path length told yet");
    state.path_length = Some(130.0);
    assert_eq!(state.span_count_value(), Some(4), "10 at 40 along 130: 0, 40, 80, 120");
    state.path_length = Some(129.0);
    assert_eq!(state.span_count_value(), Some(3));
    (state.extent, state.extent_start, state.extent_length) = (true, "20".into(), "200".into());
    assert_eq!(state.span_count_value(), Some(3), "From/To past the path's end: 109 left");
    state.span_count = "2".into();
    assert_eq!(state.span_count_value(), Some(2), "typed");
    (state.span_by_gap, state.span_gap) = (1, "5".into());
    assert_eq!((state.span_pitch_text().as_str(), state.span_pitch_value()), ("(10) + (5)", Some(15.0)));
    assert!(!state.staggered_shown(), "one side");
    // a pitch no longer than the weld leaves no gap: said in words; as a gap any space will do
    (state.span_by_gap, state.span_length, state.span_pitch) = (0, "2".into(), "1".into());
    assert!(state.spans_problem().is_some_and(|why| why.contains("2 mm")));
    (state.span_by_gap, state.span_gap) = (1, "1".into());
    assert_eq!((state.spans_problem(), state.span_pitch_value()), (None, Some(3.0)));
    state.span_by_gap = 0;
    state.respaced();
    assert_eq!(state.span_pitch, "3", "the same lengths, told by their pitch");
    // four of 10 with gaps of 30 need 130: on a path of 100 a count of 4 takes gaps of 20
    let mut four = WeldPanelState { spans: true, span_count: "4".into(), path_length: Some(100.0), ..Default::default() };
    assert_eq!((four.span_length.as_str(), four.span_gap.as_str()), ("10", "30"));
    assert!(four.spans_short().is_some_and(|why| why.contains("at most 20 mm")), "{:?}", four.spans_short());
    four.fit_spans();
    assert_eq!((four.span_gap.as_str(), four.span_pitch.as_str(), four.spans_short()), ("20", "30", None));
    // staggered, the other side starts half a pitch on and has to fit too
    (four.both_sides, four.staggered, four.span_gap) = (true, true, "30".into());
    four.fit_spans();
    assert_eq!((four.span_gap.as_str(), four.spans_short()), ("15.714", None));
    four.span_length = "40".into();
    assert!(four.spans_short().is_some_and(|why| why.contains("do not fit")));
    state.both_sides = true;
    assert!(state.staggered_shown());
    state.weld_type = WeldType::Edge;
    assert!(state.staggered_shown(), "an edge weld's too (W402)");
    // a butt weld's where the groove is open to both sides (w691)
    state.weld_type = WeldType::Butt;
    for (shape, shown) in [("square", true), ("x", true), ("flare_v", true), ("v", false), ("bevel", false)] {
        state.groove = solidcraft_engine::doc::weld::ALL_GROOVES.iter().position(|g| *g == shape).unwrap();
        assert_eq!(state.staggered_shown(), shown, "{shape}");
    }
    state.groove = 0;
    (state.mitre_joint, state.path_closes) = (true, true);
    assert!(!state.staggered_shown(), "one bead round a mitre");
}

/// B18-U3: a gusset's two feet of 65 in one weld, 2 lengths of 10 at 40 on each: the second foot's are
/// measured from its own start (row 65 and 105 on: 0 and 40), with room to its own neighbours and end.
#[test]
fn weld_lengths_on_a_second_joint_are_measured_on_it_w432() {
    use solidcraft_engine::doc::weld_fillet::PlacedSection;
    let at = |x: f64, y: f64| [x, y, 0.0];
    let length = |(number, x, y, along): (u32, f64, f64, f64)| PlacedSection {
        number,
        ends: [at(x, y), at(x, y + 10.0)],
        skip: false,
        other_side: false,
        along: [along, along + 10.0],
    };
    let row = [(1, 0.0, 0.0, 0.0), (2, 0.0, 40.0, 40.0), (3, 50.0, 0.0, 65.0), (4, 50.0, 40.0, 105.0)].map(length).to_vec();
    let mut state = WeldPanelState {
        spans: true,
        path_length: Some(65.0),
        joint_paths: vec![vec![65.0, 65.0]],
        section_runs: vec![([at(0.0, 0.0), at(0.0, 65.0)], row)],
        ..Default::default()
    };
    assert_eq!(state.span_count_value(), Some(2), "10 at 40 on 65");
    let span = |state: &WeldPanelState, number| {
        let span = state.section_span(false, number).unwrap();
        (span.start, span.room, span.run)
    };
    assert_eq!(span(&state, 2), (40.0, [10.0, 65.0], [at(0.0, 0.0), at(0.0, 65.0)]));
    assert_eq!(span(&state, 3), (0.0, [0.0, 40.0], [at(50.0, 0.0), at(50.0, 65.0)]));
    assert_eq!(span(&state, 4), (40.0, [10.0, 65.0], [at(50.0, 0.0), at(50.0, 65.0)]));
    state.section_mut(false, 3).start = Some(5.0);
    assert_eq!(span(&state, 4).1, [15.0, 65.0]);
}

/// Each side's lengths are measured on its own joints: one of 200 on the arrow side, 110 and 100 on the
/// other. The arrow side's length at 125 starts there, with room to 200; the other's row 125 is its second
/// joint's 15, with room to 100. The other way round alike, and one list told is both sides'.
#[test]
fn weld_lengths_are_measured_by_their_own_side_s_joints_w490() {
    use solidcraft_engine::doc::weld_fillet::PlacedSection;
    let row = |other_side: bool| {
        let at = |x: f64| [x, 0.0, 0.0];
        let length = PlacedSection { number: 1, ends: [at(125.0), at(135.0)], skip: false, other_side, along: [125.0, 135.0] };
        ([at(0.0), at(200.0)], vec![length])
    };
    let (one, two) = (vec![200.0], vec![110.0, 100.0]);
    let (on_one, on_two) = ((125.0, [0.0, 200.0]), (15.0, [0.0, 100.0]));
    for (joint_paths, want) in
        [(vec![one.clone(), two.clone()], [on_one, on_two]), (vec![two.clone(), one], [on_two, on_one]), (vec![two], [on_two, on_two])]
    {
        let section_runs = vec![row(false), row(true)];
        let state = WeldPanelState { spans: true, path_length: Some(200.0), joint_paths, section_runs, ..Default::default() };
        let got = [false, true].map(|side| state.section_span(side, 1).map(|span| (span.start, span.room)).unwrap());
        assert_eq!(got, want, "{:?}", state.joint_paths);
    }
}

/// B11-U7: a count typed before the first preview has told the path's length is fitted when it does:
/// 5 lengths of 10 on 120 leave 70 for 4 gaps, 17.5 each, not the 30 the box opens with. A saved
/// weld's count, typed by no one now, keeps its gap.
#[test]
fn a_count_typed_before_the_first_preview_is_fitted_when_it_comes_w335() {
    let new = || WeldPanelState { spans: true, span_count: "5".into(), ..Default::default() };
    let mut typed = new();
    typed.fit_spans();
    typed.fit_typed_count();
    assert_eq!(typed.span_gap, "30", "no path yet");
    typed.path_length = Some(120.0);
    typed.fit_typed_count();
    assert_eq!((typed.span_gap.as_str(), typed.spans_short()), ("17.5", None));
    typed.span_gap = "30".into();
    typed.fit_typed_count();
    assert_eq!(typed.span_gap, "30", "a gap typed since is the user's");
    let mut opened = new();
    opened.path_length = Some(120.0);
    opened.fit_typed_count();
    assert_eq!(opened.span_gap, "30", "a saved weld's");
}

/// B27-10: round a closed path N lengths take N pitches, each with its gap; a From/To shorter than the
/// path is open again. Round 80 across the path is 251.327 mm: 6 at 40 (240), where an open one has 7.
#[test]
fn weld_intermittent_lengths_round_a_closed_path_all_have_their_gap_w445() {
    let mut state = WeldPanelState { spans: true, path_length: Some(251.327), path_closes: true, ..Default::default() };
    assert_eq!(state.span_count_value(), Some(6));
    state.path_closes = false;
    assert_eq!(state.span_count_value(), Some(7));
    state.path_closes = true;
    (state.extent, state.extent_start, state.extent_length) = (true, "0".into(), "100".into());
    assert_eq!(state.span_count_value(), Some(3), "0, 40 and 80 of 100");
    state.extent = false;
    // nine typed: 251.327 / 9 = 27.925, so gaps of 17.925
    state.span_count = "9".into();
    assert!(state.spans_short().is_some_and(|why| why.contains("at most 17.9 mm")), "{:?}", state.spans_short());
    state.fit_spans();
    assert_eq!((state.span_gap.as_str(), state.spans_short()), ("17.925", None));

    // no count typed: told why there is none, never "a whole number" (B27-U11, B32-U4)
    (state.span_count, state.path_length) = (String::new(), None);
    assert!(state.path_awaited() && state.count_unknown().is_some_and(|why| why.contains("path")));
    state.path_length = Some(251.327);
    assert_eq!((state.path_awaited(), state.count_unknown()), (false, None));
    state.span_length = "web".into();
    assert!(state.count_unknown().is_some_and(|why| why.contains("number")));
}

#[test]
fn weld_symbol_settings_change_painted_geometry_or_labels() {
    let baseline = WeldPanelState::default();
    let signature = |state: &WeldPanelState| {
        let (defined, _, shapes, labels) = symbol_frame(state, false);
        assert!(defined);
        (format!("{shapes:?}"), labels)
    };
    let first = signature(&baseline);
    let mut variants = Vec::new();
    let mut state = baseline.clone();
    state.pick_type(WeldType::Butt);
    variants.push(("type", state));
    let mut state = baseline.clone();
    state.size.a = "4".into();
    variants.push(("a", state));
    let mut state = baseline.clone();
    state.size_by_leg = true;
    variants.push(("z", state));
    let mut state = baseline.clone();
    state.face = Face::Concave;
    variants.push(("face", state));
    let mut state = baseline.clone();
    state.side = 1;
    variants.push(("side", state));
    let mut state = baseline.clone();
    state.both_sides = true;
    variants.push(("both", state));
    let mut state = baseline.clone();
    (state.spans, state.span_count) = (true, "4".into());
    variants.push(("spans", state));
    let mut state = baseline.clone();
    state.process = "141".into();
    variants.push(("process", state));
    let mut state = baseline.clone();
    state.size.s = "5".into();
    variants.push(("deep throat", state));
    let mut state = baseline.clone();
    state.field_weld = true;
    variants.push(("field", state));
    let mut state = baseline.clone();
    state.all_around = true;
    variants.push(("all around", state));
    for (name, state) in variants {
        assert_ne!(first, signature(&state), "{name} must repaint");
    }
    // from both sides, every later change repaints too (it did not seem to in the playground)
    let mut both = baseline.clone();
    both.both_sides = true;
    let from_both = signature(&both);
    let changes: [(&str, fn(&mut WeldPanelState)); 4] = [
        ("a", |s| s.size.a = "4".into()),
        ("face", |s| s.face = Face::Concave),
        ("arrow side", |s| (s.both_sides, s.side) = (false, 0)),
        ("type", |s| s.pick_type(WeldType::Edge)),
    ];
    for (name, change) in changes {
        let mut state = both.clone();
        change(&mut state);
        assert_ne!(from_both, signature(&state), "{name} after both sides must repaint");
    }
    let mut butt = WeldPanelState::default();
    butt.pick_type(WeldType::Butt);
    let full = signature(&butt);
    butt.partial_penetration = true;
    butt.size.s = "2.5".into();
    assert_ne!(full, signature(&butt));
    let partial = signature(&butt);
    butt.size.s = "3".into();
    assert_ne!(partial, signature(&butt));
    butt.groove = 0;
    assert_ne!(partial, signature(&butt));
    let mut leg = baseline.clone();
    leg.size_by_leg = true;
    let first_leg = signature(&leg);
    leg.size.z = "7".into();
    assert_ne!(first_leg, signature(&leg));
}

/// A weld whose symbol standard this version does not know: no symbol is drawn, the panel says why and keeps the name.
#[test]
fn an_unknown_symbol_standard_is_named_in_the_panel() {
    crate::i18n::install();
    let mut state = WeldPanelState { symbol_standard: "gost_9_999_2031".into(), ..WeldPanelState::default() };
    assert!(symbol::drawn(&state).is_err());
    assert!(symbol::told(&state).is_some_and(|told| told.contains("gost_9_999_2031")));
    assert_eq!(state.symbol_standard, "gost_9_999_2031");
    state.symbol_standard = "iso2553_2019_a".into();
    assert_eq!(symbol::told(&state), None);
}

#[test]
fn weld_standards_use_the_decided_identification_position_and_keep_the_arrow() {
    use solidcraft_feature_weld::symbol_drawing::{Convention, IdentificationLine};
    let mut state = WeldPanelState::default();
    // ISO 2553:2019 4.7.1 A: the dashed line is drawn below for the arrow side and the other side alike.
    for side in [0, 1] {
        state.side = side;
        assert_eq!(symbol::convention(&state), Ok(Convention::Iso2553_2019A { identification: IdentificationLine::Below }), "side {side}");
    }
    for (name, convention) in [("iso2553_2019_b", Convention::Iso2553_2019B), ("aws_a2_4_2020", Convention::AwsA2_4_2020)] {
        state.symbol_standard = name.into();
        state.size_by_leg = true;
        for side in [0, 1] {
            state.side = side;
            assert_eq!(symbol::convention(&state), Ok(convention), "{name} side {side}");
        }
        let (defined, _, shapes, _) = symbol_frame(&state, false);
        assert!(defined);
        assert!(
            shapes.iter().any(|shape| matches!(shape,egui::Shape::Path(path) if path.fill != egui::Color32::TRANSPARENT)),
            "{name} keeps the arrowhead"
        );
    }
}

/// A method of finishing is offered where the standard has a letter for it and the weld a contour sign to
/// put it by (JIS Z 3021:2016 4.5.1.A, Table 3 No. 14 to 17). One set stays with the weld in a standard
/// without letters, which is told, and goes with a type that takes no contour.
#[test]
fn a_finishing_is_offered_by_a_contour_where_the_standard_has_letters() {
    crate::i18n::install();
    let mut state = WeldPanelState { face: Face::Concave, finishing: "chipping".into(), ..WeldPanelState::default() };
    for (name, offered) in [("iso2553_2019_a", 0), ("iso2553_2019_b", 0), ("aws_a2_4_2020", 0), ("jis_z_3021_2016", 4)] {
        state.symbol_standard = name.into();
        assert_eq!(symbol::finishings(&state).len(), offered, "{name}");
        assert_eq!(symbol::standard_told(&state).iter().any(|told| told.contains("no letter")), offered == 0, "{name}");
    }
    let (defined, ..) = symbol_frame(&state, false);
    assert!(defined);
    state.face = Face::Standard;
    assert!(symbol::finishings(&state).is_empty());
    assert!(symbol::standard_told(&state).iter().any(|told| told.contains("choose a contour")));
    state.weld_type = WeldType::Spot;
    assert_eq!(symbol::finishing(&state), None);
}

/// "On three sides" is offered where the standard has a sign for it, on a weld along a joint that does not go all
/// round, and stays to be taken off in a standard without one, which is told (GB/T 324-2008 T3 No. 7). A stud has
/// no sign in GB/T: nothing is drawn for it and the panel says so.
#[test]
fn three_sides_is_offered_in_gb_and_a_stud_is_told_to_have_no_sign_there() {
    let mut state = WeldPanelState::default();
    for (name, offered) in [("iso2553_2019_a", false), ("aws_a2_4_2020", false), ("jis_z_3021_2016", false), ("gb_t_324_2008", true)] {
        state.symbol_standard = name.into();
        assert_eq!(symbol::three_sides_offered(&state), offered, "{name}");
    }
    let lines = |state: &WeldPanelState| symbol_frame(state, false).2.len();
    let without = lines(&state);
    state.three_sides = true;
    assert!(symbol_frame(&state, false).0 && lines(&state) > without, "the bracket is drawn");
    assert!(symbol::standard_told(&state).is_empty());
    state.symbol_standard = "iso2553_2019_a".into();
    assert!(symbol::three_sides_offered(&state));
    assert!(symbol::standard_told(&state).iter().any(|told| told.contains("three sides")));

    let mut stud = WeldPanelState { symbol_standard: "gb_t_324_2008".into(), ..WeldPanelState::default() };
    stud.pick_type(WeldType::Stud);
    assert!(!symbol::three_sides_offered(&stud));
    let drawn = symbol::drawn(&stud).unwrap();
    let style = solidcraft_feature_weld::symbol_drawing::Style::default();
    assert!(drawn.draw(symbol::convention(&stud).unwrap(), style, |v| Ok((v.to_string(), v)), |_, h| h).is_err());
    assert!(symbol::standard_told(&stud).iter().any(|told| told.contains("stud weld")));
}

/// GOST 2.312-72: the two boxes are there only while it is chosen. While one is empty the panel says which and has no symbol;
/// with both the symbol is the text, its leader's head on one side of the line (three corners, one on the line).
#[test]
fn the_joint_s_two_texts_are_asked_where_the_standard_writes_them_and_named_while_empty() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Element, Field};
    /// The text boxes there are, and what is typed in the last two of them.
    struct Host(Vec<String>, [&'static str; 2]);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                if let Element::Text { value, .. } = field.element {
                    if let Some(typed) = self.1.get(self.0.len()) {
                        *value = (*typed).to_owned();
                    }
                    self.0.push(field.id.to_string());
                }
            }
        }
    }
    crate::i18n::install();
    let mut state = WeldPanelState { size_by_leg: true, ..Default::default() };
    state.size.z = "5".into();
    let top = |state: &mut WeldPanelState, typed| {
        let mut host = Host(Vec::new(), typed);
        super::sections::symbol_form::top(&mut host, state);
        host.0
    };
    assert!(top(&mut state, ["", ""]).is_empty() && symbol::standard_told(&state).is_empty(), "ISO asks for neither");
    state.symbol_standard = "gost_2_312_72".into();
    for (typed, named) in [(["", ""], "number and the weld code are not"), (["", "Т1"], "number is not"), (["5264-80", ""], "code is not")] {
        assert_eq!(top(&mut state, typed), ["symbol_joint_standard", "symbol_weld_code"]);
        assert!(matches!(symbol::standard_told(&state).as_slice(), [told] if told.contains(named)), "{typed:?}");
        let shown = symbol::drawn(&state).unwrap().shown(symbol::convention(&state).unwrap(), 1.0);
        assert!(symbol::written(&state, shown).is_err());
    }
    // (a line break typed or pasted is a space)
    top(&mut state, ["5264-80", "Т1\n"]);
    assert!(state.weld_code == "Т1 " && symbol::standard_told(&state).is_empty(), "{:?}", state.weld_code);
    let (defined, _, shapes, labels) = symbol_frame(&state, false);
    assert!(defined);
    assert_eq!(labels, ["ГОСТ 5264-80-Т1-", "5"]);
    let heads: Vec<_> = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Path(path) if path.fill != egui::Color32::TRANSPARENT => Some(path.points.clone()),
            _ => None,
        })
        .collect();
    let [head] = heads.as_slice() else { panic!("one arrowhead and no flag: {heads:?}") };
    let [tip, side, base] = head.as_slice() else { panic!("a triangle: {head:?}") };
    let right_angle = (*side - *base).normalized().dot((*tip - *base).normalized());
    assert!(right_angle.abs() < 1e-3, "its back is square to the line, so it lies on one side of it: {head:?}");
}

/// GOST's sign "take the reinforcement off" needs a method of finishing: one is offered, by its name alone, on a groove's
/// flat face and nowhere else, and the sign is on the symbol only once it is chosen.
#[test]
fn a_finishing_is_offered_in_gost_on_a_groove_s_flat_face_and_brings_its_sign() {
    use solidcraft_feature_weld::symbol_drawing::Contour;
    let mut state = WeldPanelState { weld_type: WeldType::Butt, face: Face::Flat, symbol_standard: "gost_2_312_72".into(), ..Default::default() };
    (state.joint_standard, state.weld_code) = ("5264-80".into(), "С2".into());
    let contour = |state: &WeldPanelState| {
        let shown = symbol::drawn(state).unwrap().shown(symbol::convention(state).unwrap(), 1.0);
        symbol::written(state, shown).unwrap().arrow_side.unwrap().contour
    };
    let offered = symbol::finishings(&state);
    assert!(offered.len() == 4 && offered.iter().all(|(_, letter)| letter.is_empty()), "{offered:?}");
    assert_eq!(contour(&state), None);
    state.finishing = "grinding".into();
    assert_eq!(contour(&state), Some(Contour::Flush));
    state.face = Face::Convex;
    assert!(symbol::finishings(&state).is_empty());
    (state.weld_type, state.face) = (WeldType::Fillet, Face::Flat);
    assert!(symbol::finishings(&state).is_empty());
}

#[test]
fn weld_symbol_iso_a_side_shows_by_the_line_the_symbol_sits_on() {
    use solidcraft_engine::geom::paper::Item;
    use solidcraft_feature_weld::symbol_drawing::{Style, TextRole};
    use solidcraft_kernel::api::record::Seg2;
    let h = Style::default().height_mm;
    let mut state = WeldPanelState::default();
    // Arrow side: the size sits above the continuous line (y = 0). Other side: below the dashed line,
    // which runs close below the continuous line (within one lettering height).
    for side in [0, 1] {
        state.side = side;
        let record = symbol::record(&state).expect("record");
        let drawing = record
            .draw(
                symbol::convention(&state).unwrap(),
                Style::default(),
                |v| Ok((v.to_string(), v)),
                |text, height| text.chars().count() as f64 * height * 0.6,
            )
            .expect("drawing");
        let dashed: Vec<f64> = drawing
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Stroke { path, pattern: Some(_), .. } => Some(path),
                _ => None,
            })
            .flatten()
            .filter_map(|seg| match seg {
                Seg2::Line { a, b } => Some([a.y, b.y]),
                _ => None,
            })
            .flatten()
            .collect();
        let line = dashed.first().copied().unwrap_or_default();
        assert!(
            !dashed.is_empty() && dashed.iter().all(|y| (y - line).abs() < 1e-9) && line < 0.0 && line > -h,
            "side {side}: dashed line close below, {dashed:?}"
        );
        let size = drawing.text.iter().find(|text| matches!(text.role, TextRole::Size(_))).expect("size label");
        let placed = if side == 0 { (size.baseline.y - 0.25 * h).abs() < 1e-9 } else { size.baseline.y < line };
        assert!(placed, "side {side}: size at {}, dashed line at {line}", size.baseline.y);
    }
}

#[test]
fn weld_body_exposes_dimension_edits_to_a_host_without_a_canvas() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Accessory, Element, Field};

    #[derive(Default)]
    struct Host {
        groups: Vec<String>,
        dimensions: Vec<String>,
    }
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                match field.element {
                    Element::Content(crate::tool_form::Content::Caption(_)) => self.groups.push(field.id.into()),
                    Element::Accessory(Accessory::WeldSize(section)) => {
                        for row in section.rows {
                            self.dimensions.push(row.name.into());
                            if row.name == "a" {
                                *row.value = "10".into();
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    crate::i18n::install();
    let mut state = WeldPanelState::default();
    let mut host = Host::default();
    assert_eq!(show_body(&mut host, &mut state), WeldPanelEvent::None);
    // (the extent and look sections are gone; notices show only when there is one)
    assert_eq!(host.groups, ["type", "where", "size", "length", "face", "advanced", "passes", "tolerances", "process"]);
    assert_eq!(host.dimensions, ["a"]);
    state.size_by_leg = true;
    assert_eq!(
        symbol::record(&state).unwrap().arrow_side.unwrap().size,
        Some(solidcraft_feature_weld::symbol_drawing::Size::Leg(10.0 * std::f64::consts::SQRT_2))
    );
}

#[test]
fn weld_made_list_shows_each_weld_and_its_edit_button_opens_it() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Element, Field};

    #[derive(Default)]
    struct Host(Vec<(String, bool)>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                if field.id.starts_with("made_")
                    && let Element::Action { enabled, clicked, .. } = field.element
                {
                    self.0.push((field.id.to_string(), enabled));
                    // the second weld's button is clicked
                    *clicked = field.id == "made_8";
                }
            }
        }
    }

    crate::i18n::install();
    let mut state = WeldPanelState::default();
    let mut host = Host::default();
    assert_eq!(show_body(&mut host, &mut state), WeldPanelEvent::None);
    assert!(host.0.is_empty(), "no list before a weld is made");
    state.made = vec![(7, "W1 Fillet".into(), true), (8, "W2 Spot".into(), false)];
    let mut host = Host::default();
    assert_eq!(show_body(&mut host, &mut state), WeldPanelEvent::EditMade(8));
    // the weld edited now has no button to open it
    assert_eq!(host.0, [("made_7".to_owned(), false), ("made_8".to_owned(), true)]);
}

#[test]
fn weld_advanced_has_no_density() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Accessory, Element, Field};

    #[derive(Default)]
    struct Host(Vec<String>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                self.0.push(field.id.into());
                if let Element::Accessory(Accessory::WeldSize(section)) = field.element {
                    self.0.extend(section.rows.iter().map(|row| row.name.to_string()));
                }
            }
        }
    }

    crate::i18n::install();
    for weld_type in [WeldType::Fillet, WeldType::Butt, WeldType::Edge, WeldType::Plug] {
        let mut state = WeldPanelState { advanced_open: true, ..WeldPanelState::default() };
        state.pick_type(weld_type);
        let mut host = Host::default();
        let _event = show_body(&mut host, &mut state);
        assert!(!host.0.iter().any(|id| id == "density"), "{weld_type:?}: {:?}", host.0);
        // only a fillet's penetration is left there; fillet and groove passes have their own section
        assert_eq!(host.0.iter().any(|id| id == "advanced"), weld_type == WeldType::Fillet, "{weld_type:?}");
        assert_eq!(host.0.iter().any(|id| id == "passes_open"), matches!(weld_type, WeldType::Fillet | WeldType::Butt), "{weld_type:?}");
    }
}

/// W645: the own tolerance values asked of each weld: what it is judged by, and on that joint; none along a sketch.
#[test]
fn own_tolerance_values_are_asked_where_the_weld_is_judged_by_them_w645() {
    let asked = |state: &WeldPanelState| state.tolerances_asked().iter().map(|(deviation, ..)| deviation.key()).collect::<Vec<_>>();
    let of = |weld_type| {
        let mut state = WeldPanelState::default();
        state.pick_type(weld_type);
        state
    };
    let mut fillet = of(WeldType::Fillet);
    assert_eq!(asked(&fillet), ["gap", "overlap"], "a flat face is neither convex nor concave");
    fillet.face = Face::Concave;
    assert_eq!(asked(&fillet), ["gap", "overlap", "concavity"]);
    (fillet.face, fillet.floating) = (Face::Convex, true);
    assert!(asked(&fillet).is_empty(), "no parts stand to each other");

    let mut butt = of(WeldType::Butt);
    assert_eq!(asked(&butt), ["tilt", "misalignment"]);
    // a bevel and a fillet of its own behind the stem of a T: the fillet's, not the angle of the plates
    (butt.t_one_face, butt.both_sides, butt.other) = (true, true, Some(Box::new(of(WeldType::Fillet))));
    assert_eq!(asked(&butt), ["gap", "overlap"]);
    assert_eq!(asked(&of(WeldType::Edge)), ["gap", "overlap", "tilt", "drift", "misalignment"]);
    let mut stud = of(WeldType::Stud);
    assert_eq!(asked(&stud), ["toe"], "a stud of size d stands on its face");
    stud.stud_picked = true;
    assert_eq!(asked(&stud), ["gap", "overlap", "tilt", "toe"]);
    assert!([WeldType::Spot, WeldType::Seam, WeldType::Plug, WeldType::Tack, WeldType::Surfacing].map(of).iter().all(|s| asked(s).is_empty()));

    // what is typed goes along; a text that is no length does so only while its box is shown; each type keeps its own
    let mut state = of(WeldType::Fillet);
    state.face = Face::Convex;
    state.tolerances = [("convexity", "abc"), ("gap", "2"), ("overlap", " ")].map(|(key, text)| (key.to_owned(), text.to_owned())).into();
    let sent = |state: &WeldPanelState| state.tolerances_sent().into_iter().map(|(key, text)| format!("{key} {text}")).collect::<Vec<_>>();
    assert_eq!(sent(&state), ["convexity abc", "gap 2"]);
    state.face = Face::Flat;
    assert_eq!(sent(&state), ["gap 2"]);
    state.pick_type(WeldType::Edge);
    assert!(sent(&state).is_empty());
    state.pick_type(WeldType::Fillet);
    assert_eq!(sent(&state), ["gap 2"]);
}

#[test]
fn weld_equal_leg_hint_uses_the_parsed_number_and_hides_for_expressions() {
    crate::i18n::install();
    let mut state = WeldPanelState::default();
    state.size.a = "5".into();
    assert_eq!(sections::size::leg_hint(&state).unwrap(), "z = 7.071 mm (equal legs)");
    state.size_by_leg = true;
    state.size.z = "10".into();
    assert_eq!(sections::size::leg_hint(&state).unwrap(), "a = 7.071 mm (equal legs)");
    for input in ["plate/2", "3 mm", "NaN", "inf", "", "-1"] {
        state.size.z = input.into();
        assert!(sections::size::leg_hint(&state).is_none(), "{input}");
    }
}

/// W63: only the size a fillet is set by has an arrow, an empty box's at the size it shows (the equal leg of a5 is
/// 5√2). A drag writes that box as typing does, bare in the design's unit, and throat and leg go together.
#[test]
fn only_the_size_that_is_set_has_an_arrow_w63() {
    let mut state = WeldPanelState::default();
    let sizes = |state: &WeldPanelState| state.arrow_sizes().into_iter().map(|(letter, text)| format!("{letter} {text}")).collect::<Vec<_>>();
    state.size.a = "5".into();
    assert_eq!(sizes(&state), ["a 5"]);
    state.size_dragged("a", 6.0);
    assert_eq!((state.size.a.as_str(), state.size.z.parse::<f64>().unwrap()), ("6", 6.0 * std::f64::consts::SQRT_2));
    state.size_by_leg = true;
    state.size_dragged("z", 10.0);
    assert_eq!(sizes(&state), ["z 10"]);
    (state.unequal_legs, state.size.z) = (true, "7.071".into());
    state.size_dragged("z2", 8.5);
    assert_eq!((state.size.z.as_str(), state.size.z2.as_str(), sizes(&state).len()), ("7.071", "8.5", 2));
    state.weld_type = WeldType::Butt;
    state.add_fillet = true;
    assert!(sizes(&state).is_empty());
    (state.weld_type, state.unit) = (WeldType::Fillet, ("in".into(), 25.4));
    state.size_dragged("z1", 6.35);
    assert_eq!(state.size.z1, "0.25");
}

/// W63: a curved face's height, a partial depth and a stud's diameter have an arrow where they have a box, an empty box's at
/// the size it is built with; a drag writes that box alone. A full, flat butt weld has none, nor a spot, nor a
/// stud picked by its part.
#[test]
fn heights_depths_and_diameters_have_an_arrow_with_their_box_w63() {
    let letters = |state: &WeldPanelState| state.arrow_sizes().into_iter().map(|(letter, _)| letter).collect::<Vec<_>>();
    let mut state = WeldPanelState { face: Face::Convex, ..WeldPanelState::default() };
    assert_eq!(letters(&state), ["a", "h"]);
    state.size_dragged("h", 1.5);
    assert_eq!((state.size.h.as_str(), state.arrow_sizes()[1].1.as_str()), ("1.5", "1.5"));
    (state.weld_type, state.partial_penetration) = (WeldType::Butt, true);
    state.size_dragged("s", 4.0);
    assert_eq!((letters(&state), state.size.s.as_str()), (vec!["h", "s"], "4"));
    (state.face, state.partial_penetration) = (Face::Flat, false);
    assert!(letters(&state).is_empty());
    state.weld_type = WeldType::Spot;
    assert!(letters(&state).is_empty());
    state.weld_type = WeldType::Stud;
    assert_eq!(state.arrow_sizes(), [("d", "5.0".to_owned())]);
    state.size_dragged("d", 6.0);
    assert_eq!((state.size.d.as_str(), state.size.h.as_str(), state.size.s.as_str()), ("6", "1.5", "4"));
    state.stud_picked = true;
    assert!(letters(&state).is_empty());
}

/// H82 (W63): a corner's cutout filled has an arrow for what it has a box for: a curved face's height and a partial depth,
/// never a throat or a leg.
#[test]
fn a_filled_corner_has_the_arrows_of_its_boxes_h82() {
    let letters = |state: &WeldPanelState| state.arrow_sizes().into_iter().map(|(letter, _)| letter).collect::<Vec<_>>();
    let mut state = WeldPanelState { face: Face::Convex, no_path: true, ..WeldPanelState::default() };
    assert_eq!(letters(&state), ["h"]);
    (state.weld_type, state.partial_penetration) = (WeldType::Butt, true);
    assert_eq!(letters(&state), ["h", "s"]);
    (state.weld_type, state.face) = (WeldType::Fillet, Face::Flat);
    assert!(letters(&state).is_empty());
}

/// B15-U4, W391: the leg box takes the throat's own weld: 3 / cos 30° in a 60 degree corner, a sheet's 1.41
/// as 1.994; a box that says the same size already stays as written.
#[test]
fn switching_between_throat_and_leg_keeps_the_weld_s_size() {
    let mut state = WeldPanelState::default();
    for (throat, per_throat, before, want) in [
        ("3", std::f64::consts::SQRT_2, "4.2", "4.2"),
        ("3", 1.154_700_538, "4.2", "3.464"),
        ("1.41", std::f64::consts::SQRT_2, "4.2", "1.994"),
        ("1.41", std::f64::consts::SQRT_2, "2", "2"),
        ("1.41", 1.154_700_538, "2", "1.628"),
        ("plate/2", std::f64::consts::SQRT_2, "8", "8"),
    ] {
        (state.size.a, state.size.z, state.leg_per_throat) = (throat.into(), before.into(), per_throat);
        sections::size::carry_size(&mut state);
        assert_eq!(state.size.z, want, "a {throat}, {per_throat} times");
    }
}

#[test]
fn editing_fillet_size_preserves_the_physical_weld_when_switching_dimension() {
    use solidcraft_feature_weld::symbol_drawing::Size;
    let ctx = context();
    let mut state = WeldPanelState::default();
    let type_dimension = |state: &mut WeldPanelState, letter, input: &str| {
        state.size_by_leg = letter == "z";
        if state.size_by_leg {
            state.size.z.clear();
        } else {
            state.size.a.clear();
        }
        state.focus_dimension = Some(letter);
        render(&ctx, state, false, vec![]);
        render(&ctx, state, false, vec![Event::Text(input.into())]);
    };
    type_dimension(&mut state, "a", "10");
    assert_eq!(state.size.a, "10");
    state.size_by_leg = true;
    assert_eq!(symbol::record(&state).unwrap().arrow_side.unwrap().size, Some(Size::Leg(10.0 * std::f64::consts::SQRT_2)));
    type_dimension(&mut state, "z", "8");
    assert_eq!(state.size.z, "8");
    state.size_by_leg = false;
    assert_eq!(symbol::record(&state).unwrap().arrow_side.unwrap().size, Some(Size::Throat(8.0 / std::f64::consts::SQRT_2)));
    type_dimension(&mut state, "a", "plate/2");
    assert_eq!((&*state.size.a, &*state.size.z), ("plate/2", "8"));
}

#[test]
fn weld_sketch_dimension_click_focuses_the_corresponding_field() {
    let ctx = context();
    let mut state = WeldPanelState { advanced_open: true, ..WeldPanelState::default() };
    state.size.z1 = "4".into();
    state.size.z2 = "6".into();
    render(&ctx, &mut state, false, vec![]);
    // unequal legs typed: their two letters replace the throat's
    for letter in ["z1", "z2"] {
        let rect = solidcraft_ui_registry::rect_of(&format!("weld:dimension:{letter}")).unwrap();
        click(&ctx, &mut state, rect.center());
        assert!(ctx.memory(|m| m.focused().is_some()), "{letter} focuses an expression editor");
        assert!(state.focus_dimension.is_none(), "{letter} was consumed by its field");
    }
}

/// W479: the other side's own weld behind a web leaning at 60 degrees: its a3 is a leg of 2 x 3 = 6 there,
/// not the arrow side's 3 / cos 30 = 3.464, in its boxes and in an AWS sign.
#[test]
fn the_other_side_s_throat_and_leg_follow_its_own_corner_w479() {
    use solidcraft_feature_weld::symbol_drawing::Size;
    let mut state = WeldPanelState { both_sides: true, symbol_standard: "aws_a2_4_2020".into(), ..WeldPanelState::default() };
    (state.leg_per_throat, state.other_leg_per_throat) = (1.154_700_538, 2.0);
    (state.size.a, state.size.z) = ("3".into(), "4.2".into());
    state.other = Some(Box::new(WeldPanelState { other: None, ..state.clone() }));
    state.other_in_step();
    let symbol = symbol::drawn(&state).unwrap();
    let sizes = [symbol.arrow_side, symbol.other_side].map(|side| side.and_then(|side| side.size));
    assert_eq!(sizes, [Some(Size::Leg(3.5)), Some(Size::Leg(6.0))]);
    let other = state.other.as_deref_mut().unwrap();
    sections::size::carry_size(other);
    assert_eq!(other.size.z, "6");
    sections::size::carry_size(&mut state);
    assert_eq!(state.size.z, "3.464");
}

/// W62 Q3 (AlexanderMech, 21 Dec): under Both, a tick gives the other side a weld of its own, and Editing
/// says whose Type, Size and Finish the panel shows. The rest stays the weld's.
#[test]
fn weld_other_side_gets_a_weld_of_its_own_in_the_side_panel_w471() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Accessory, Element, Field};
    use solidcraft_feature_weld::symbol_drawing::Size;

    /// Lists the fields shown, and sets the tick, the switch and the throat where asked.
    #[derive(Default)]
    struct Host {
        ids: Vec<String>,
        own: Option<bool>,
        editing: Option<usize>,
        throat: Option<&'static str>,
    }
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                self.ids.push(field.id.to_string());
                match (field.id, field.element) {
                    ("other_own", Element::Toggle(_, on)) => *on = self.own.unwrap_or(*on),
                    ("editing_side", Element::Choice { selected, .. }) => *selected = self.editing.unwrap_or(*selected),
                    (_, Element::Accessory(Accessory::WeldSize(section))) => {
                        for row in section.rows {
                            if let ("a", Some(text)) = (row.name, self.throat) {
                                *row.value = text.into();
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    crate::i18n::install();
    let pass = |state: &mut WeldPanelState, mut host: Host| {
        let _event = show_body(&mut host, state);
        host.ids
    };
    let has = |ids: &[String], id: &str| ids.iter().any(|shown| shown == id);
    let mut state = WeldPanelState { spans: true, ..WeldPanelState::default() };
    state.size.a = "5".into();
    assert!(!has(&pass(&mut state, Host::default()), "other_own"), "one side: nothing to tell apart");
    state.both_sides = true;
    let ids = pass(&mut state, Host::default());
    assert!(has(&ids, "other_own") && has(&ids, "staggered") && !has(&ids, "editing_side"), "{ids:?}");
    // ticked: the other side's boxes, its throat typed
    pass(&mut state, Host { own: Some(true), ..Host::default() });
    assert!(state.edits_other());
    let ids = pass(&mut state, Host { throat: Some("3"), ..Host::default() });
    assert!(["editing_side", "symbol_other_type", "face_profile", "size_up_to", "spans"].iter().all(|id| has(&ids, id)), "{ids:?}");
    assert!(["weld_type", "ends", "staggered"].iter().all(|id| !has(&ids, id)), "{ids:?}");
    let other = state.other.as_deref().expect("a weld of its own");
    assert_eq!((state.size.a.as_str(), other.size.a.as_str()), ("5", "3"));
    let record = symbol::record(&state).expect("record");
    let sizes = [record.arrow_side, record.other_side].map(|side| side.and_then(|side| side.size));
    assert_eq!(sizes, [Some(Size::Throat(5.0)), Some(Size::Throat(3.0))]);
    // its own lengths (W478): off here, on in front; From/To is the weld's, under the arrow side
    assert!(!has(&ids, "extent") && has(&ids, "span_length"), "{ids:?}");
    state.other.as_deref_mut().unwrap().spans = false;
    let ids = pass(&mut state, Host::default());
    assert!(has(&ids, "spans") && !has(&ids, "span_length"), "{ids:?}");
    assert!(state.spans && state.in_rows(false) && !state.in_rows(true));
    (state.span_count, state.path_length) = ("3".into(), Some(120.0));
    let record = symbol::record(&state).expect("record");
    let counts = [record.arrow_side, record.other_side].map(|side| side.and_then(|side| side.intermittent?.count));
    assert_eq!(counts, [Some(3), None]);
    // back to the arrow side: its own boxes, the other side's weld kept
    pass(&mut state, Host { editing: Some(0), ..Host::default() });
    let ids = pass(&mut state, Host { throat: Some("6"), ..Host::default() });
    assert!(has(&ids, "weld_type") && has(&ids, "ends") && !has(&ids, "symbol_other_type"), "{ids:?}");
    assert_eq!((state.size.a.as_str(), state.other.as_deref().map(|other| other.size.a.as_str())), ("6", Some("3")));
    // unticked: the same weld on both sides again
    pass(&mut state, Host { own: Some(false), ..Host::default() });
    assert!(state.other.is_none() && state.both_sides);
    // a T cut from one face: always another weld behind the stem, so the switch alone
    let mut t = WeldPanelState::default();
    t.pick_type(WeldType::Butt);
    (t.t_one_face, t.both_sides, t.other) = (true, true, Some(Box::default()));
    let ids = pass(&mut t, Host::default());
    assert!(has(&ids, "editing_side") && !has(&ids, "other_own"), "{ids:?}");
}

#[test]
fn weld_side_is_three_icons_with_the_side_names_as_hover_text() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Control, Element, Field};

    #[derive(Default)]
    struct Host(Vec<(Vec<String>, Vec<String>)>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                if field.id == "side"
                    && let Element::Control(Control::Icons { labels, icons, selected, .. }) = field.element
                {
                    // the other side is clicked
                    *selected = 1;
                    self.0.push((labels.iter().map(|s| s.to_string()).collect(), icons.iter().map(|s| s.to_string()).collect()));
                }
            }
        }
    }

    crate::i18n::install();
    let mut state = WeldPanelState::default();
    let mut host = Host::default();
    let _event = show_body(&mut host, &mut state);
    let [(labels, icons)] = host.0.as_slice() else { panic!("one side control: {:?}", host.0) };
    assert_eq!(labels, &["ui.weld.arrow", "ui.weld.other", "ui.weld.both_sides"]);
    for (label, icon) in labels.iter().zip(icons) {
        assert_ne!(tr(label), label.as_str(), "{label} has hover text");
        assert_ne!(crate::icon_svg::resolve(icon).master, crate::icon_svg::PLACEHOLDER, "{icon} is drawn");
    }
    assert_eq!((state.side, state.both_sides), (1, false));
}

/// B21-U1: Side was offered on an X and a K, not on a double U or J, which are cut from both faces too.
#[test]
fn every_groove_cut_from_both_faces_offers_its_side() {
    for (groove, name) in solidcraft_engine::doc::weld::GROOVES.iter().enumerate() {
        let mut state = WeldPanelState::default();
        state.pick_type(WeldType::Butt);
        state.groove = groove;
        // (Test change: a square gap and a single groove had none, B20-U3)
        assert!(super::sections::sided(&state), "{name}");
    }
}

/// B21-U2, B21-U3: a flare weld on parts offers its side (the far channel, or both) and no root bead, whose
/// place is that far channel; a V keeps its root.
#[test]
fn a_flare_weld_offers_its_side_and_no_root_w422() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::Field;

    #[derive(Default)]
    struct Host(Vec<String>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            self.0.extend(fields.iter().map(|field| field.id.to_string()));
        }
    }

    crate::i18n::install();
    for name in ["v", "flare_bevel", "flare_v"] {
        let mut state = WeldPanelState::default();
        state.pick_type(WeldType::Butt);
        state.groove = solidcraft_engine::doc::weld::ALL_GROOVES.iter().position(|g| *g == name).unwrap();
        state.root = 2;
        let mut host = Host::default();
        let _event = show_body(&mut host, &mut state);
        let has = |id: &str| host.0.iter().any(|field| field == id);
        let flare = name != "v";
        assert_eq!((has("root"), state.root), (!flare, if flare { 0 } else { 2 }), "{name}");
        assert!(!flare || has("side"), "{name}: {:?}", host.0);
        assert_eq!(has("back_run_after"), !flare, "W51: a backing run's order, {name}");
    }
}

#[test]
fn weld_fillet_all_around_is_offered_and_keeps_its_side_with_no_ends() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::Field;

    #[derive(Default)]
    struct Host(Vec<String>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            self.0.extend(fields.iter().map(|field| field.id.to_string()));
        }
    }

    crate::i18n::install();
    let shown = |state: &mut WeldPanelState| {
        let mut host = Host::default();
        let _event = show_body(&mut host, state);
        host.0
    };
    let has = |ids: &[String], id: &str| ids.iter().any(|field| field == id);
    let mut state = WeldPanelState::default();
    let open = shown(&mut state);
    assert!(
        has(&open, "side") && has(&open, "ends") && has(&open, "last_end") && has(&open, "all_around") && !has(&open, "all_around_hint"),
        "{open:?}"
    );
    // 6c: intermittent, both shapes go to every length
    assert!(!has(&open, "ends_hint"), "{open:?}");
    state.spans = true;
    assert!(has(&shown(&mut state), "ends_hint"));
    state.spans = false;
    // W89: a surfacing layer's rows take lengths, no From/To and no end shapes; a smooth layer neither
    let mut layer = WeldPanelState::default();
    layer.pick_type(WeldType::Surfacing);
    let rows = shown(&mut layer);
    assert!(has(&rows, "spans") && !has(&rows, "span_length") && !has(&rows, "extent") && !has(&rows, "ends"), "{rows:?}");
    (layer.spans, layer.path_length) = (true, Some(150.0));
    assert!(has(&shown(&mut layer), "span_length") && layer.in_rows(false));
    // lengths of 10 with gaps of 30 on rows of 150: they start at 0, 40, 80 and 120
    assert_eq!(layer.span_count_value(), Some(4));
    layer.surfacing_rows = false;
    assert!(!has(&shown(&mut layer), "spans") && !layer.in_rows(false));
    // nothing to go round: All around is not offered, unless it is on (W116)
    state.no_way_around = true;
    assert!(!has(&shown(&mut state), "all_around"));
    state.all_around = true;
    assert!(has(&shown(&mut state), "all_around"));
    (state.no_way_around, state.all_around) = (false, false);
    // a ring round a tube is all around by itself, with no ends; it keeps its side (12 Dec: other
    // side = the tube's inside, both = inside and outside) (Test change: the side was hidden)
    state.closed_run = true;
    state.side = 1;
    let closed = shown(&mut state);
    assert!(
        has(&closed, "all_around") && has(&closed, "all_around_hint") && has(&closed, "side") && !has(&closed, "ends") && !has(&closed, "last_end"),
        "{closed:?}"
    );
    // #24180 W10: the ring takes From/To and intermittent lengths
    assert!(has(&closed, "extent") && has(&closed, "spans"), "{closed:?}");
    // laid in lengths it has ends, and All around would set nothing (B13 U1, U3)
    for (extent, spans) in [(true, false), (false, true)] {
        (state.extent, state.spans) = (extent, spans);
        let part = shown(&mut state);
        assert!(has(&part, "ends") && has(&part, "last_end") && has(&part, "all_around_hint") && !has(&part, "all_around"), "{part:?}");
    }
    (state.extent, state.spans) = (false, false);
    assert_eq!((state.side, state.both_sides), (1, false));
    assert!(!super::sections::symbol_form::not_built(&state).iter().any(|said| said.contains("other side")), "the inside is built");
    // a tube standing 0.5 mm off its plate: no ends and no corners either (B14 U1)
    (state.closed_run, state.round_gap) = (false, true);
    let off = shown(&mut state);
    assert!(!has(&off, "ends") && !has(&off, "last_end") && !has(&off, "fillet_corners") && has(&off, "all_around"), "{off:?}");
    state.round_gap = false;
    // all around an open joint keeps its side too, and has no ends (Test change: the side was
    // hidden and the ends shown)
    state.closed_run = false;
    state.all_around = true;
    let around = shown(&mut state);
    assert!(has(&around, "side") && !has(&around, "ends") && !has(&around, "last_end") && has(&around, "all_around_hint"), "{around:?}");
    // on a sketch (T79): its side of the path and of the sketch, no all around and no both sides;
    // lengths and ends as on parts
    let mut sketched = WeldPanelState { floating: true, sketch_chain: Some(true), ..WeldPanelState::default() };
    let ids = shown(&mut sketched);
    assert!(["side", "flip_up", "float_angle", "extent", "spans", "ends"].iter().all(|id| has(&ids, id)), "{ids:?}");
    assert!(!has(&ids, "all_around") && !has(&ids, "builds_as"), "{ids:?}");
    // a groove's own boxes: its shape and sizes, a side only where one plate is prepared
    sketched.pick_type(WeldType::Butt);
    let ids = shown(&mut sketched);
    assert!(["builds_as", "groove_width", "root_gap", "float_angle", "root_face", "flip_up"].iter().all(|id| has(&ids, id)), "{ids:?}");
    assert!(!has(&ids, "side") && !has(&ids, "root_radius"), "{ids:?}");
    assert_eq!(sketched.groove_width, "10.394", "a V of 50 degrees in plates 10 thick");
    for (groove, side, radius, width) in [(2, true, false, true), (4, true, true, true), (9, false, true, true), (11, true, false, false)] {
        sketched.groove = groove;
        let ids = shown(&mut sketched);
        let got = (has(&ids, "side"), has(&ids, "root_radius"), has(&ids, "groove_width"));
        assert_eq!(got, (side, radius, width), "{}: {ids:?}", sketched.groove_name());
    }
    // the list shows every groove once
    let mut listed = super::sections::symbol_form::GROOVE_ORDER;
    listed.sort_unstable();
    assert!(listed.iter().copied().eq(0..solidcraft_engine::doc::weld::ALL_GROOVES.len()), "{listed:?}");
    // its symbol carries the gap and the angle; one between plates carries neither (15 Dec)
    sketched.groove = 1;
    sketched.root_gap = "3".into();
    let marks = |state: &WeldPanelState| super::symbol::record(state).unwrap().arrow_side.map(|side| (side.gap_mm, side.angle_deg));
    assert_eq!(marks(&sketched), Some((Some(3.0), Some(50.0))));
    let on_parts = WeldPanelState { weld_type: WeldType::Butt, groove: 1, groove_read: true, root_gap: "3".into(), ..Default::default() };
    assert_eq!(marks(&on_parts), Some((None, None)));
    // another weld type has no such mark in the panel
    state.pick_type(WeldType::Butt);
    assert!(!has(&shown(&mut state), "all_around"));
    // pg2-4: tacks and spots take Instances to skip alone, no From/To or intermittent rows; a
    // skip does not carry over from another type
    state.section_mut(false, 2).skip = true;
    for kind in [WeldType::Tack, WeldType::Spot] {
        state.pick_type(kind);
        let ids = shown(&mut state);
        assert!(has(&ids, "section_skip") && !has(&ids, "spans") && !has(&ids, "extent"), "{kind:?}: {ids:?}");
        assert!(state.sections.is_empty(), "{kind:?}");
    }
}

/// B4-U5, B4-U7: on a mitre an edge weld offers what the butt does there: Blended toes, no Concave,
/// and each empty size shows what is used (toes 4 mm apart, 1 high, run out 2; a flat mark as wide as
/// the wall). On two plates' ends it offers Concave, not Blended toes, and its width is both edges.
#[test]
fn an_edge_weld_on_a_mitre_offers_blended_toes_and_shows_its_width_w454() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Accessory, Control, Element, Field};
    use solidcraft_feature_weld::symbol_drawing::Contour;

    #[derive(Default)]
    struct Host(Vec<&'static str>, Vec<(&'static str, String)>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                match field.element {
                    Element::Control(Control::Icons { labels, .. }) if field.id == "face_profile" => self.0 = labels.to_vec(),
                    Element::Accessory(Accessory::WeldSize(section)) if field.id == "size_figure" => {
                        self.1 = section.rows.iter().map(|row| (row.name, row.placeholder.to_owned())).collect();
                    }
                    _ => {}
                }
            }
        }
    }

    crate::i18n::install();
    let shown = |state: &mut WeldPanelState| {
        let mut host = Host::default();
        let _event = show_body(&mut host, state);
        (host.0, host.1.into_iter().map(|(name, empty)| format!("{name} {empty}")).collect::<Vec<_>>())
    };
    let mut state = WeldPanelState::default();
    state.pick_type(WeldType::Edge);
    (state.mitre_joint, state.face, state.blend_toes) = (true, Face::Convex, true);
    let (finishes, sizes) = shown(&mut state);
    assert!(finishes.contains(&"Blended toes") && !finishes.contains(&"ui.weld.concave"), "{finishes:?}");
    assert_eq!(sizes, ["w 4", "h 1", "o 2", "s not on the symbol"]);
    assert_eq!(symbol::record(&state).unwrap().arrow_side.unwrap().contour, Some(Contour::ToesBlended));
    (state.face, state.blend_toes) = (Face::Flat, false);
    assert_eq!(shown(&mut state).1, ["w the wall", "s not on the symbol"]);
    // picked on another joint: the finish it has not goes back to none
    (state.mitre_joint, state.face, state.blend_toes) = (false, Face::Convex, true);
    let (finishes, sizes) = shown(&mut state);
    assert!(!finishes.contains(&"Blended toes") && finishes.contains(&"ui.weld.concave"), "{finishes:?}");
    assert!(!state.blend_toes);
    assert_eq!(sizes.first().map(String::as_str), Some("w both edges"));
    // a groove round a tube as wide as the round one it stands on: the level face alone (H128)
    let mut state = WeldPanelState { weld_type: WeldType::Butt, level_only: true, face: Face::Convex, ..Default::default() };
    assert_eq!(shown(&mut state).0, ["ui.weld.face.standard", "ui.weld.face.flat_flush"]);
    assert!(state.face == Face::Standard);
}

/// W390 (B2-U1, U2, U4): on a box corner's relief the panel shows only what the fill has: its face,
/// that face's height, its process and look; a side only where its face makes the two sides differ.
/// What was set before is taken back, not saved unseen.
#[test]
fn weld_filling_a_relief_shows_only_the_settings_it_has_w390() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::Field;

    #[derive(Default)]
    struct Host(Vec<String>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            self.0.extend(fields.iter().map(|field| field.id.to_string()));
        }
    }

    crate::i18n::install();
    let shown = |state: &mut WeldPanelState| {
        let mut host = Host::default();
        let _event = show_body(&mut host, state);
        host.0
    };
    let gone = ["size_mode", "size_up_to", "penetration", "all_around", "fillet_corners", "ends", "last_end", "advanced", "extent", "spans"];
    for kind in [WeldType::Fillet, WeldType::Edge, WeldType::Butt] {
        let mut state = WeldPanelState::default();
        state.pick_type(kind);
        (state.all_around, state.ends, state.last_end, state.partial_penetration) = (true, 1, 2, true);
        (state.size.z1, state.size.z2) = ("4".into(), "6".into());
        // on another joint nothing is taken back
        state.keep_what_a_fill_has();
        assert!(state.all_around && state.partial_penetration, "{kind:?}");
        (state.no_path, state.no_corners) = (true, true);
        state.keep_what_a_fill_has();
        assert!(!state.all_around && !state.legs_unequal() && (state.ends, state.last_end) == (0, 0), "{kind:?}");
        // (a butt weld alone goes as deep as asked: w611)
        assert_eq!(state.partial_penetration, kind == WeldType::Butt, "{kind:?}");
        state.partial_penetration = false;
        (state.face, state.no_other_side) = (Face::Flat, state.fill_is_flush());
        let ids = shown(&mut state);
        let has = |ids: &[String], id: &str| ids.iter().any(|field| field == id);
        assert!(!gone.iter().any(|id| has(&ids, id) != (kind == WeldType::Butt && *id == "penetration")), "{kind:?}: {ids:?}");
        assert!(!has(&ids, "side") && !has(&ids, "size_figure"), "{kind:?}: {ids:?}");
        assert!(has(&ids, "face_profile") && has(&ids, "size_fill"), "{kind:?}: {ids:?}");
        // a crown has its height, and a side it can stand on
        state.face = Face::Convex;
        state.no_other_side = state.fill_is_flush();
        assert_eq!((state.size_letters(), state.no_other_side), (vec!["h"], None), "{kind:?}");
        assert_eq!(has(&shown(&mut state), "side"), kind != WeldType::Butt, "{kind:?}");
        // picks on another joint bring all of it back
        state.no_path = false;
        assert!(has(&shown(&mut state), "size_figure"), "{kind:?}");
    }
}

/// B16-U1, B44-U7: while the joint picked is being read, its side, All around, corners and ends are
/// greyed, not offered; corners until its bead is back. B7-U7: an edge weld's closed cap has no ends.
/// B30-U2: a box section's other side is called its inside.
#[test]
fn weld_options_wait_until_the_joint_is_read_w447() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Element, Field};

    #[derive(Default)]
    struct Host(Vec<(String, bool)>, String);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                if let ("side_hint", Element::Hint(text)) = (field.id, &field.element) {
                    self.1 = (*text).to_owned();
                }
                self.0.push((field.id.to_owned(), field.enabled));
            }
        }
    }

    crate::i18n::install();
    let shown = |state: &mut WeldPanelState| {
        let mut host = Host::default();
        let _event = show_body(&mut host, state);
        host
    };
    let on = |host: &Host, id: &str| host.0.iter().find(|(field, _)| field == id).map(|(_, enabled)| *enabled);
    let ids = ["side", "all_around", "ends", "last_end", "fillet_corners"];
    let mut state = WeldPanelState { joint_unread: true, bead_unread: true, ..WeldPanelState::default() };
    let host = shown(&mut state);
    assert_eq!(ids.map(|id| on(&host, id)), [Some(false); 5], "{:?}", host.0);
    assert!(host.1.contains("still being read"), "{}", host.1);
    state.joint_unread = false;
    let host = shown(&mut state);
    assert_eq!(ids.map(|id| on(&host, id)), [Some(true), Some(true), Some(true), Some(true), Some(false)], "{:?}", host.0);
    assert!(host.1.contains("far side of the standing part"), "{}", host.1);
    state.other_inside = true;
    assert!(shown(&mut state).1.contains("inside the tube or box section"));

    let mut edge = WeldPanelState::default();
    edge.pick_type(WeldType::Edge);
    assert_eq!(on(&shown(&mut edge), "ends"), Some(true));
    edge.closed_run = true;
    let host = shown(&mut edge);
    assert_eq!((on(&host, "ends"), on(&host, "last_end")), (None, None), "{:?}", host.0);
}

/// pg2 W2: where the parts give the weld no other side (as read with the preview), the side
/// choice is not shown (W116), nor its hint; elsewhere it is offered with the usual hint. Corners
/// is not shown for a bead that turns none. A butt weld on a T cut from one face (14 Dec, the side follows the model)
/// offers its side, Both too (AlexanderMech, 21 Dec: the bevel and a fillet behind the stem).
#[test]
fn weld_side_and_corners_are_shown_only_where_the_parts_have_them() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Control, Element, Field};

    type Side = (bool, Option<String>, Option<(usize, String)>);
    #[derive(Default)]
    struct Host(Option<Side>, Option<String>, bool);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                self.2 |= matches!(field.id, "corners" | "fillet_corners");
                match (field.id, &field.element) {
                    ("side", Element::Control(Control::Icons { off, .. })) => {
                        self.0 = Some((field.enabled, field.help.map(str::to_owned), off.map(|(at, why)| (at, why.to_owned()))));
                    }
                    ("side_hint", Element::Hint(text)) => self.1 = Some((*text).to_owned()),
                    _ => {}
                }
            }
        }
    }

    crate::i18n::install();
    let shown = |state: &mut WeldPanelState| {
        let mut host = Host::default();
        let _event = show_body(&mut host, state);
        (host.0, host.1, host.2)
    };
    let mut state = WeldPanelState::default();
    let (side, hint, corners) = shown(&mut state);
    assert!(corners, "Corners is offered until a bead is read");
    assert_eq!(side, Some((true, None, None)));
    assert!(hint.as_deref().is_some_and(|h| h.starts_with("Other side")), "{hint:?}");
    state.no_other_side = Some("No other side here: there is no corner behind the standing part.");
    state.no_corners = true;
    assert_eq!(shown(&mut state), (None, None, false));
    state.pick_type(WeldType::Edge);
    assert_eq!(shown(&mut state), (None, None, false));
    state.no_corners = false;
    assert!(shown(&mut state).2, "an edge weld that turns a corner");
    // a single-bevel T: no side offered until read as one; then Both as well
    // (Test change: Both was greyed there until his ruling of 21 Dec)
    state.no_other_side = None;
    // an edge weld on a mitre: its other side is the opposite seam, not the plates' far ends (B23-U7)
    let hint = |state: &mut WeldPanelState| shown(state).1.unwrap_or_default();
    assert!(hint(&mut state).contains("far ends"));
    state.mitre_joint = true;
    assert!(hint(&mut state).contains("opposite seam"));
    state.mitre_joint = false;
    state.pick_type(WeldType::Butt);
    // a single groove: Both, a backing run on its back; the other side alone greyed with why (W97)
    // (Test change: no side was shown there, nor on a square gap: B20-U3)
    let (side, ..) = shown(&mut state);
    assert!(matches!(&side, Some((true, None, Some((1, why)))) if why.contains("Both gives it a backing run")), "{side:?}");
    // a mitre has two seams, whatever groove its cut faces were taken for
    state.mitre_joint = true;
    assert_eq!(shown(&mut state).0, Some((true, None, None)));
    assert!(hint(&mut state).contains("opposite seam"));
    state.mitre_joint = false;
    let single = std::mem::take(&mut state.groove);
    assert_eq!(state.groove_name(), "square");
    assert_eq!(shown(&mut state).0, Some((true, None, None)), "a square gap is open both ways");
    state.groove = single;
    state.t_one_face = true;
    state.both_sides = true;
    let (side, ..) = shown(&mut state);
    assert_eq!(side, Some((true, None, None)));
    assert!(state.both_sides, "Both stays on a T cut from one face");
}

/// pg2 task 8: a point of a sketch picked for spots offers all the sketch's points; a fillet, or
/// no sketch point picked, does not.
#[test]
fn weld_spots_on_a_sketch_point_offer_all_its_points() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::Field;

    #[derive(Default)]
    struct Host(Vec<String>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            self.0.extend(fields.iter().map(|field| field.id.to_string()));
        }
    }

    crate::i18n::install();
    let offered = |weld_type: WeldType, sketch_points: bool| {
        let mut state = WeldPanelState::default();
        state.pick_type(weld_type);
        state.sketch_points = sketch_points;
        let mut host = Host::default();
        let _event = show_body(&mut host, &mut state);
        host.0.iter().any(|id| id == "all_sketch_points")
    };
    assert!(offered(WeldType::Spot, true));
    assert!(!offered(WeldType::Spot, false));
    assert!(!offered(WeldType::Fillet, true));
}

/// 6a: the Length section has a box with the path's length its preview told, and nothing before a
/// preview has told one; a shorter one typed there is a From/To, the whole path again is none.
#[test]
fn weld_length_section_edits_the_path_length() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Element, Field, Numeric};

    /// The length shown, and the one typed over it.
    #[derive(Default)]
    struct Host(Option<f64>, Option<f64>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields.into_iter().filter(|field| field.id == "path_length") {
                let Element::Numeric(Numeric::Number(_, value, ..)) = field.element else { panic!("a box to type in") };
                self.0 = Some(*value);
                *value = self.1.unwrap_or(*value);
            }
        }
    }

    crate::i18n::install();
    let typed = |state: &mut WeldPanelState, length: Option<f64>| {
        let mut host = Host(None, length);
        let _event = show_body(&mut host, state);
        host.0
    };
    let mut state = WeldPanelState { weld_type: WeldType::Butt, ..Default::default() };
    assert_eq!(typed(&mut state, None), None);
    state.path_length = Some(120.0);
    assert_eq!(typed(&mut state, Some(50.0)), Some(120.0));
    assert!(state.extent);
    assert_eq!((state.extent_start.as_str(), state.extent_length.as_str()), ("0", "50"));
    // from its own start, moved back where the length would run past the path's end
    state.extent_start = "40".into();
    assert_eq!(typed(&mut state, Some(100.0)), Some(50.0));
    assert_eq!((state.extent_start.as_str(), state.extent_length.as_str()), ("20", "100"));
    assert_eq!(typed(&mut state, Some(120.0)), Some(100.0));
    assert!(state.extent, "its boxes stay");
    assert_eq!((state.extent_start.as_str(), state.extent_length.as_str()), ("0", "120"));
}

/// 6d: a length picked in the view gets its box in the Length section: ‹ › step to the one after
/// and before (none past the row's ends), its start and end shapes are its own (the weld's shape
/// is not saved again), the edited ones are listed, Back to the row and Reset all sections clear,
/// and Instances to skip turns the view's checkboxes on and lists the skipped numbers.
#[test]
fn weld_section_box_steps_edits_lists_and_goes_back_to_the_row() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Content, Control, Element, Field, Numeric};
    use solidcraft_engine::doc::weld_fillet::PlacedSection;

    /// The ids and texts shown; plays the user on `press`: a click, or `number` or `choice` set.
    #[derive(Default)]
    struct Host {
        shown: Vec<(String, String)>,
        press: &'static str,
        number: Option<f64>,
        choice: Option<usize>,
    }
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for mut field in fields {
                let hit = field.id == self.press;
                let mut text = String::new();
                match &mut field.element {
                    Element::Action { clicked, row_label, .. } => {
                        text = row_label.unwrap_or_default().to_owned();
                        **clicked = hit;
                    }
                    Element::Control(Control::Actions { buttons }) => {
                        for (target, _, enabled, clicked) in buttons.iter_mut() {
                            **clicked = *target == self.press && *enabled;
                        }
                    }
                    Element::Control(Control::Pick { text: shown, pick, .. }) => {
                        text = shown.to_string();
                        **pick = hit;
                    }
                    Element::Content(Content::Heading(title)) => text = title.to_string(),
                    Element::Hint(hint) => text = hint.to_string(),
                    Element::Numeric(Numeric::Number(_, value, ..)) if hit => **value = self.number.unwrap_or(**value),
                    Element::Choice { selected, .. } if hit => **selected = self.choice.unwrap_or(**selected),
                    _ => {}
                }
                self.shown.push((field.id.to_string(), text));
            }
        }
    }

    crate::i18n::install();
    let play = |state: &mut WeldPanelState, press: &'static str, number: Option<f64>, choice: Option<usize>| {
        let mut host = Host { press, number, choice, ..Default::default() };
        let _event = show_body(&mut host, state);
        host.shown
    };
    let text = |shown: &[(String, String)], id: &str| shown.iter().find(|(key, _)| key == id).map(|(_, text)| text.clone());
    let at = |x: f64| [x, 0.0, 0.0];
    let placed = |number, a, b| PlacedSection { number, ends: [at(a), at(b)], skip: false, other_side: false, along: [a, b] };
    let row = vec![placed(1, 0.0, 10.0), placed(2, 40.0, 50.0), placed(3, 80.0, 90.0)];
    let mut state = WeldPanelState { spans: true, section_runs: vec![([at(0.0), at(100.0)], row)], ..Default::default() };

    // nothing picked: no box, nothing skipped
    let shown = play(&mut state, "", None, None);
    assert_eq!(text(&shown, "section_title"), None);
    assert_eq!(text(&shown, "section_skip").as_deref(), Some("None"));
    // picked in the view: its box, and ‹ › to its neighbours, none past the last
    state.section_picked = Some((false, 2));
    let shown = play(&mut state, "weld:section next", None, None);
    assert_eq!(text(&shown, "section_title").as_deref(), Some("Section 2 of 3"));
    assert_eq!(state.section_picked, Some((false, 3)));
    play(&mut state, "weld:section next", None, None);
    assert_eq!(state.section_picked, Some((false, 3)), "no length after the last");
    play(&mut state, "weld:section previous", None, None);
    assert_eq!(state.section_picked, Some((false, 2)));
    // its own start and start end; the weld's shape chosen again is the weld's
    play(&mut state, "section_start", Some(45.0), None);
    assert_eq!(state.section_span(false, 2).map(|s| s.start), Some(45.0));
    play(&mut state, "section_ends", None, Some(1));
    assert_eq!(state.sections[0].ends.as_deref(), Some("tapered"));
    play(&mut state, "section_last_end", None, Some(2));
    play(&mut state, "section_ends", None, Some(0));
    assert_eq!((state.sections[0].ends.as_deref(), state.sections[0].last_end.as_deref()), (None, Some("rounded")));
    assert_eq!(state.sections.len(), 1, "{:?}", state.sections);
    // Back to the row; the edited one stays listed
    let shown = play(&mut state, "section_back", None, None);
    assert_eq!(state.section_picked, None);
    assert_eq!(text(&shown, "section_edited").as_deref(), Some("Edited: section 2"));
    assert_eq!(text(&play(&mut state, "", None, None), "section_title"), None);
    // Instances to skip: the view's checkboxes on (the view ticks 3), its numbers listed
    play(&mut state, "section_skip", None, None);
    assert!(state.skipping);
    state.section_mut(false, 3).skip = true;
    assert_eq!(text(&play(&mut state, "", None, None), "section_skip").as_deref(), Some("3"));
    // Reset all sections: edits and skips gone
    play(&mut state, "section_reset", None, None);
    assert!(state.sections.is_empty());
    // no longer intermittent: back to the whole row
    (state.section_picked, state.spans) = (Some((false, 1)), false);
    play(&mut state, "", None, None);
    assert_eq!((state.section_picked, state.skipping), (None, false));
}

/// w530: no label under Length is wider than "Weld process", a row of every type: a wider one takes the
/// room of every box in the panel ("Throat a" was cut) and then widens the panel itself. In mm and in
/// inches, a section picked and one edited.
#[test]
fn from_to_and_intermittent_leave_the_panel_its_width_w530() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Control, Element, Field, Numeric};
    use solidcraft_engine::doc::weld_fillet::PlacedSection;
    #[derive(Default)]
    struct Labels(Vec<(String, String)>);
    impl ToolBody for Labels {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                let label = match &field.element {
                    Element::Text { label, .. } | Element::Choice { label, .. } => Some(*label),
                    Element::Numeric(Numeric::Number(label, ..)) => Some(*label),
                    Element::Control(Control::Pick { label, tip, .. }) => {
                        assert!(tip.starts_with("Instances to skip: ") && self.0.last().is_some_and(|(id, _)| id == "a line"), "{tip}");
                        Some(*label)
                    }
                    Element::Action { row_label, .. } => *row_label,
                    // the box to skip some has its name on the line above it, and in its tip for a screen reader
                    Element::Hint(line) if field.id == "section_skip_label" => {
                        assert_eq!(*line, "Instances to skip");
                        self.0.push(("a line".into(), String::new()));
                        None
                    }
                    _ => None,
                };
                if let Some(label) = label {
                    self.0.push((field.id.to_string(), label.to_owned()));
                }
            }
        }
    }
    let ctx = context();
    let placed =
        |number: u32, a: f64, b: f64| PlacedSection { number, ends: [[a, 0.0, 0.0], [b, 0.0, 0.0]], skip: false, other_side: false, along: [a, b] };
    let mut labels = Labels::default();
    for unit in [("mm", 1.0), ("in", 25.4)] {
        for by_gap in [0, 1] {
            let row = vec![placed(1, 0.0, 10.0), placed(2, 40.0, 50.0)];
            let mut state = WeldPanelState {
                unit: (unit.0.to_owned(), unit.1),
                extent: true,
                spans: true,
                span_by_gap: by_gap,
                section_runs: vec![([[0.0; 3], [100.0, 0.0, 0.0]], row)],
                section_picked: Some((false, 2)),
                ..Default::default()
            };
            state.section_mut(false, 2).start = Some(45.0);
            show_body(&mut labels, &mut state);
            // (From and To picked, W32: a box more for each)
            for to in [false, true] {
                state.limits.at(to).picked = Some(serde_json::json!({"plane": "YZ"}));
            }
            show_body(&mut labels, &mut state);
            for id in ["extent_from_offset", "extent_to_offset"] {
                assert!(labels.0.iter().any(|(shown, _)| shown == id), "{id} is shown");
            }
        }
    }
    let length: Vec<_> = labels.0.iter().filter(|(id, _)| ["extent_", "span_", "section_"].iter().any(|start| id.starts_with(start))).collect();
    for id in ["extent_start", "extent_length", "span_length", "span_gap", "span_pitch", "span_count", "section_skip"] {
        assert!(length.iter().any(|(shown, _)| shown == id), "{id} is shown: {length:?}");
    }
    let mut output = ctx.run_ui(RawInput::default(), |ui| {
        let most = crate::ui_kit::ContentWidth::label(ui, "Weld process");
        for (id, label) in &length {
            let wide = crate::ui_kit::ContentWidth::label(ui, label);
            assert!(wide <= most, "{id}: {label:?} is {wide} wide, the column has {most}");
        }
    });
    output.textures_delta.clear();
}

/// w530: a stud weld's two boxes ask each for its own part.
#[test]
fn a_stud_s_plate_box_asks_for_the_plate_w530() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Accessory, Element, Field};
    #[derive(Default)]
    struct Prompts(Vec<String>);
    impl ToolBody for Prompts {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                if let Element::Accessory(Accessory::GeometryPick(pick, _)) = &field.element {
                    self.0.push(pick.prompt.to_owned());
                }
            }
        }
    }
    crate::i18n::install();
    let mut state = WeldPanelState::default();
    state.pick_type(WeldType::Stud);
    let mut prompts = Prompts::default();
    show_body(&mut prompts, &mut state);
    assert_eq!(prompts.0, [tr!("ui.weld.pick.stud"), "Pick the plate's face"]);
}

/// w530: every finish of a weld type has a mark of its own (an edge weld's Concave had none's).
#[test]
fn every_finish_has_its_own_icon_w530() {
    for typ in [WeldType::Fillet, WeldType::Butt, WeldType::Edge, WeldType::Plug] {
        let marks = ["none", "flat", "convex", "concave"];
        let icons: std::collections::BTreeSet<_> = marks.into_iter().map(|mark| sections::finish_icon(typ, mark)).collect();
        assert_eq!(icons.len(), 4, "{typ:?}: {icons:?}");
        for icon in icons {
            assert_ne!(crate::icon_svg::resolve(icon).master, crate::icon_svg::PLACEHOLDER, "{icon}");
        }
    }
}

/// w530: a stud picked by its own part: the symbol never shows the hidden box's 5, but the size the
/// builder told, 10; one clicked on a plate has the box's.
#[test]
fn a_picked_stud_s_symbol_has_the_part_s_size_w530() {
    use solidcraft_engine::doc::weld_build::WeldNotice as Told;
    use solidcraft_feature_weld::symbol_drawing::Size;
    use solidcraft_feature_weld::weld_stud::StudNotice;
    let mut state = WeldPanelState::default();
    state.pick_type(WeldType::Stud);
    let size = |state: &WeldPanelState| symbol::drawn(state).unwrap().arrow_side.unwrap().size;
    assert_eq!(size(&state), Some(Size::Nominal(5.0)));
    state.stud_picked = true;
    assert_eq!(size(&state), None, "not read yet");
    state.built = std::sync::Arc::from([Told::Stud(StudNotice::Size { diameter: 10.0 })]);
    assert_eq!(size(&state), Some(Size::Nominal(10.0)));
}

/// The second half's face and height (#24180 W23): a pro option under Advanced, fillets only,
/// shown once the "Different shape per half" switch is on.
#[test]
fn the_second_half_rows_show_only_with_different_halves_on_a_fillet() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    #[derive(Default)]
    struct Host(Vec<String>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<crate::tool_form::Field<'_>>) {
            self.0.extend(fields.into_iter().map(|field| field.id.to_string()));
        }
    }
    let shown = |state: &mut WeldPanelState| {
        let mut host = Host::default();
        show_body(&mut host, state);
        ["different_halves", "h1", "face2_profile", "h2"].into_iter().filter(|id| host.0.iter().any(|f| f == id)).collect::<Vec<_>>()
    };
    crate::i18n::install();
    let mut state = WeldPanelState::default();
    assert!(shown(&mut state).is_empty(), "Advanced closed");
    state.advanced_open = true;
    assert_eq!(shown(&mut state), ["different_halves"]);
    state.different_halves = true;
    assert_eq!(shown(&mut state), ["different_halves", "h1", "face2_profile", "h2"]);
    state.pick_type(WeldType::Butt);
    assert!(shown(&mut state).is_empty(), "a butt weld has one face");
}

/// W62: while the other side of a fillet is edited, "Throat with penetration" is that side's own. A throat of 5 with 7
/// in all on both; 4 typed for the other side leaves the 7 in front. Its halves are its own too (H46): switched on there,
/// the arrow side has one face, and they stay on while the arrow side is edited.
#[test]
fn the_penetration_typed_for_the_other_side_is_its_own_w920() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Accessory, Element};
    #[derive(Default)]
    struct Host(Vec<String>, Option<&'static str>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<crate::tool_form::Field<'_>>) {
            for field in fields {
                self.0.push(field.id.to_string());
                if let Element::Accessory(Accessory::WeldSize(section)) = field.element {
                    for row in section.rows {
                        if let ("s", Some(text)) = (row.name, self.1) {
                            *row.value = text.into();
                        }
                    }
                }
            }
        }
    }
    let pass = |state: &mut WeldPanelState, typed: Option<&'static str>| {
        let mut host = Host(Vec::new(), typed);
        let _event = show_body(&mut host, state);
        host.0
    };
    let has = |ids: &[String], id: &str| ids.iter().any(|shown| shown == id);
    crate::i18n::install();
    let mut state = WeldPanelState { both_sides: true, advanced_open: true, ..WeldPanelState::default() };
    (state.size.a, state.size.s) = ("5".into(), "7".into());
    state.other = Some(Box::new(WeldPanelState { other: None, ..state.clone() }));
    state.other_in_step();
    state.editing_other = true;
    let ids = pass(&mut state, Some("4"));
    assert!(has(&ids, "advanced_values") && has(&ids, "different_halves") && !has(&ids, "face2_profile"), "{ids:?}");
    state.other.as_mut().unwrap().different_halves = true;
    let ids = pass(&mut state, None);
    assert!(has(&ids, "face2_profile") && !state.different_halves, "{ids:?}");
    let own = |state: &WeldPanelState| (state.size.s.clone(), state.other.as_ref().map(|other| other.size.s.clone()));
    assert_eq!(own(&state), ("7".into(), Some("4".into())));
    state.editing_other = false;
    let ids = pass(&mut state, Some("8"));
    assert!(has(&ids, "advanced_values") && has(&ids, "different_halves") && !has(&ids, "face2_profile"), "{ids:?}");
    assert!(state.other.as_ref().unwrap().different_halves);
    assert_eq!(own(&state), ("8".into(), Some("4".into())));
}

/// On a sketch the panel offers what can be welded there: a fillet's corners, shape per half and penetration
/// (told as not drawn, W494), no ends round a closed path but in lengths (B27-U8), an edge weld's corners
/// (B27-U9), and a root only for a groove open on one face (B27-U6).
#[test]
fn a_weld_on_a_sketch_offers_only_what_it_builds_w459() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    #[derive(Default)]
    struct Host(Vec<String>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<crate::tool_form::Field<'_>>) {
            self.0.extend(fields.into_iter().map(|field| field.id.to_string()));
        }
    }
    let shown = |state: &mut WeldPanelState| {
        let mut host = Host::default();
        show_body(&mut host, state);
        let ids = ["fillet_corners", "corners", "root", "ends", "advanced_values", "different_halves"];
        ids.into_iter().filter(|id| host.0.iter().any(|f| f == id)).collect::<Vec<_>>()
    };
    crate::i18n::install();
    let mut state = WeldPanelState { floating: true, advanced_open: true, ..WeldPanelState::default() };
    assert_eq!(shown(&mut state), ["fillet_corners", "ends", "advanced_values", "different_halves"]);
    (state.path_closes, state.no_corners) = (true, true);
    assert_eq!(shown(&mut state), ["advanced_values", "different_halves"], "a circle");
    state.extent = true;
    assert_eq!(shown(&mut state), ["ends", "advanced_values", "different_halves"], "part of a circle");
    state.pick_type(WeldType::Edge);
    (state.extent, state.path_closes, state.no_corners) = (false, false, false);
    assert_eq!(shown(&mut state), ["corners", "ends"]);
    state.pick_type(WeldType::Butt);
    let groove = |state: &mut WeldPanelState, name: &str| {
        state.groove = solidcraft_engine::doc::weld::ALL_GROOVES.iter().position(|g| *g == name).unwrap();
    };
    groove(&mut state, "v");
    assert_eq!(shown(&mut state), ["root"]);
    groove(&mut state, "x");
    assert!(shown(&mut state).is_empty(), "welded from both faces");
}

/// W599: Spacing and Gap are not there for one length, but for one staggered against the other side's; Corners has
/// the ways that turn a corner otherwise than Wrapped, and no row without any; a T's own weld has no switch in the
/// symbol editor either.
#[test]
fn the_panel_offers_only_what_differs_w599() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Element, Field};
    /// Each row, with the names of a choice's ways and the one chosen.
    #[derive(Default)]
    struct Host(Vec<(String, Vec<String>, usize)>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                let (names, at) = match &field.element {
                    Element::Choice { selected, options, .. } => (options.iter().map(|name| name.to_string()).collect(), **selected),
                    _ => (Vec::new(), 0),
                };
                self.0.push((field.id.to_string(), names, at));
            }
        }
    }
    let row = |state: &mut WeldPanelState, id: &str| {
        let mut host = Host::default();
        show_body(&mut host, state);
        host.0.into_iter().find(|row| row.0 == id).map(|(_, names, at)| (names.join(" "), at))
    };
    crate::i18n::install();
    let mut state = WeldPanelState { spans: true, both_sides: true, ..Default::default() };
    for (count, there) in [("", true), ("1", false), ("12", true)] {
        state.span_count = count.into();
        assert_eq!((row(&mut state, "span_by_gap").is_some(), row(&mut state, "span_gap").is_some()), (there, there), "{count:?}");
    }
    (state.span_count, state.staggered) = ("1".into(), true);
    assert!(row(&mut state, "span_gap").is_some(), "the other side's lies half a pitch on");

    // (a corner: where, how it turns, whether it can be mitred, whether it rounds)
    let corner = |mitres: bool, rounds: bool| vec![([0.0; 3], "wrapped", mitres, rounds)];
    let mut state = WeldPanelState::default();
    let all = Some(("Wrapped Mitred".to_owned(), 0));
    assert_eq!(row(&mut state, "fillet_corners"), all, "not read yet");
    state.preview_corners = corner(true, false);
    assert_eq!(row(&mut state, "fillet_corners"), all);
    state.preview_corners = corner(false, false);
    state.fillet_corners = 1;
    assert_eq!(row(&mut state, "fillet_corners"), None, "none can be mitred");
    assert_eq!(row(&mut state, "wrap_all_corners"), None);
    state.pick_type(WeldType::Edge);
    state.preview_corners = corner(true, true);
    state.corners = 1;
    assert_eq!(row(&mut state, "corners"), Some(("Mitred Rounded Wrapped".to_owned(), 1)));
    state.preview_corners = corner(true, false);
    assert_eq!(row(&mut state, "corners"), Some(("Mitred Wrapped".to_owned(), 1)), "over a fold rounded is wrapped");
    assert_eq!(state.corners, 1, "what was chosen is kept");

    let own = |state: &mut WeldPanelState| {
        let mut host = Host::default();
        super::sections::symbol_form::other_side(&mut host, state);
        host.0.iter().any(|row| row.0 == "symbol_other_own")
    };
    let mut t = WeldPanelState { both_sides: true, ..Default::default() };
    assert!(own(&mut t));
    t.pick_type(WeldType::Butt);
    (t.t_one_face, t.other) = (true, Some(Box::default()));
    assert!(!own(&mut t));
}

/// W599: a spot's sign put on the other side too, in the symbol editor, is on the symbol alone, saved as such and
/// told; taken off, the symbol is the weld's again. The arrow side's taken off, the weld is on the other side. A
/// fillet's Both left from before is not a spot's. In AWS the row of spots has its count to set. The second sign's size
/// is the weld's, 5 and then 8. A resistance spot's sign stands on the middle of the line, where a second would hide
/// under the first: it is there once, on the side ticked last.
#[test]
fn a_spot_s_second_sign_is_kept_on_the_symbol_alone_w599() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Element, Field};
    use solidcraft_feature_weld::symbol_drawing::{Kind, Size};
    /// Clicks the tick `0`; the rows shown.
    struct Host(&'static str, Vec<String>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                self.1.push(field.id.to_string());
                if let Element::Toggle(_, value) = field.element
                    && field.id == self.0
                {
                    *value = !*value;
                }
            }
        }
    }
    let click = |state: &mut WeldPanelState, tick: &'static str| {
        let mut host = Host(tick, Vec::new());
        super::sections::symbol_form::arrow_side(&mut host, state);
        super::sections::symbol_form::other_side(&mut host, state);
    };
    let signs = |state: &WeldPanelState| {
        let drawn = symbol::drawn(state).unwrap();
        [drawn.arrow_side, drawn.other_side].map(|side| side.map(|side| (side.kind, side.size)))
    };
    crate::i18n::install();
    let mut state = WeldPanelState { both_sides: true, ..Default::default() };
    state.pick_type(WeldType::Spot);
    state.size.d = "5".into();
    let sign = |kind: Kind, d: f64| Some((kind, Some(Size::Nominal(d))));
    let spot = sign(Kind::ResistanceSpot, 5.0);
    assert_eq!(signs(&state), [spot, None], "Both was the fillet's");
    click(&mut state, "symbol_on_other");
    assert_eq!((state.side, signs(&state), state.by_hand.is_empty()), (1, [None, spot], true));
    click(&mut state, "symbol_on_arrow");
    assert_eq!((state.side, signs(&state), state.by_hand.is_empty()), (0, [spot, None], true));

    state.process = "111".into();
    let spot = sign(Kind::Spot, 5.0);
    assert_eq!(signs(&state), [spot, None], "made by an arc");
    click(&mut state, "symbol_on_other");
    assert_eq!(signs(&state), [spot, spot]);
    assert!(state.by_hand.other_side.sign == Some(Some(Kind::Spot)) && symbol::told(&state).is_some());
    state.size.d = "8".into();
    let spot = sign(Kind::Spot, 8.0);
    assert_eq!(signs(&state), [spot, spot], "the second sign's size is the weld's");
    click(&mut state, "symbol_on_other");
    assert!(state.by_hand.is_empty() && signs(&state) == [spot, None]);
    click(&mut state, "symbol_on_arrow");
    assert_eq!((state.side, signs(&state)), (1, [None, spot]));

    state.symbol_standard = "aws_a2_4_2020".into();
    let mut host = Host("", Vec::new());
    super::sections::symbol_form::symbol_only_side(&mut host, &mut state, true);
    assert!(host.1.iter().any(|id| id == "symbol_only_other_count"), "{:?}", host.1);
}

/// W582: a row shows only where it does something. Layers: a weld built in more than one pass on a side, or set
/// side by side before, or more than one if it were; Pass height: not beside passes set by their number; one symbol for the spots: an even row
/// of the ones there; Process texture: a process that has one; Skipped: more than one spot; Wrap all corners: a
/// corner that is not wrapped.
#[test]
fn a_row_that_does_nothing_is_not_shown_w582() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use solidcraft_engine::doc::weld_build::WeldNotice as Told;
    use solidcraft_engine::doc::weld_fillet::PlacedSection;
    #[derive(Default)]
    struct Host(Vec<String>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<crate::tool_form::Field<'_>>) {
            for field in fields {
                self.0.push(field.id.to_string());
                if let crate::tool_form::Element::Section { children, .. } = field.element {
                    self.fields(children);
                }
            }
        }
    }
    let has = |state: &mut WeldPanelState, id: &str| {
        let mut host = Host::default();
        show_body(&mut host, state);
        host.0.iter().any(|field| field == id)
    };
    crate::i18n::install();
    let mut state = WeldPanelState { passes_open: true, ..Default::default() };
    assert!(!has(&mut state, "passes_vertical") && has(&mut state, "pass_height"), "one pass");
    for told in [Told::PassLayout { layout: vec![1, 2] }, Told::OtherSidePasses { layout: vec![1, 2], limit: None }, Told::MoreSideBySide] {
        state.built = std::sync::Arc::from([told]);
        state.layers_told();
        assert!(has(&mut state, "passes_vertical"), "{:?}", state.built);
    }
    state.built = std::sync::Arc::from([]);
    state.layers_told();
    assert!(!has(&mut state, "passes_vertical"), "one pass either way");
    state.passes_vertical = 1;
    assert!(has(&mut state, "passes_vertical"), "to be set back");
    state.passes_shown = true;
    assert!(!has(&mut state, "pass_height") && has(&mut state, "passes_layout"));

    assert!(has(&mut state, "bead_texture"), "MAG");
    state.preview_corners = vec![([0.0; 3], "wrapped", true, false)];
    assert!(!has(&mut state, "wrap_all_corners"), "all are");
    state.turn_corner([0.0; 3], "wrapped", false);
    assert!(has(&mut state, "wrap_all_corners"), "one clicked to a mitre");
    state.corners_at.clear();
    state.fillet_corners = 1;
    assert!(has(&mut state, "wrap_all_corners"), "all mitred");

    state.pick_type(WeldType::Spot);
    assert!(!has(&mut state, "bead_texture"), "a resistance spot has none");
    let spots = |xs: &[f64]| xs.iter().map(|&x| [x, 0.0, 0.0]).collect::<Vec<_>>();
    state.spot_points = spots(&[0.0, 30.0, 60.0]);
    assert!(has(&mut state, "spots_grouped"));
    state.spot_points = spots(&[0.0, 60.0, 30.0]);
    assert!(has(&mut state, "spots_grouped"), "clicked out of order");
    state.spot_points = spots(&[0.0, 30.0, 70.0]);
    assert!(!has(&mut state, "spots_grouped"), "30 and 40 apart");
    // the one at 45 left out, the rest are 30 apart
    let placed = |number: u32, x: f64, skip: bool| PlacedSection { number, ends: [[x, 0.0, 0.0]; 2], skip, other_side: false, along: [0.0; 2] };
    let row = vec![placed(1, 0.0, false), placed(2, 30.0, false), placed(3, 45.0, true), placed(4, 60.0, false)];
    state.spot_points = spots(&[0.0, 30.0, 45.0, 60.0]);
    state.built = std::sync::Arc::from([Told::Sections { run: [[0.0; 3], [60.0, 0.0, 0.0]], sections: row.clone() }]);
    assert!(has(&mut state, "spots_grouped"));

    state.section_runs = vec![([[0.0; 3]; 2], row[..2].to_vec())];
    assert!(has(&mut state, "section_skip"));
    state.section_runs = vec![([[0.0; 3]; 2], row[..1].to_vec())];
    assert!(!has(&mut state, "section_skip"), "one spot");
    state.skipping = true;
    assert!(has(&mut state, "section_skip"));
}

/// W639: All around in the Edge section stands where the edges picked run on in a loop, on or off, and where it is on
/// and lays none; not with nothing picked, on edges that close their loop themselves, or on a sketch. A row of studs or
/// plugs built evenly has its one symbol to tick. The height of a melt-through has its box beside that root alone.
#[test]
fn an_edge_s_loop_a_row_of_studs_and_a_root_s_height_have_their_rows_w639() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use solidcraft_engine::doc::weld_build::WeldNotice as Told;
    #[derive(Default)]
    struct Host(Vec<String>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<crate::tool_form::Field<'_>>) {
            for field in fields {
                self.0.push(field.id.to_string());
                if let crate::tool_form::Element::Section { children, .. } = field.element {
                    self.fields(children);
                }
            }
        }
    }
    crate::i18n::install();
    let has = |state: &mut WeldPanelState, id: &str| {
        let mut host = Host::default();
        let _event = show_body(&mut host, state);
        host.0.iter().any(|field| field == id)
    };
    let mut edge = WeldPanelState::default();
    edge.pick_type(WeldType::Edge);
    assert!(!has(&mut edge, "all_around"), "nothing picked");
    edge.pick_list().push("one edge".into());
    for (on, closed, no_way, floating, shown) in [
        (false, false, false, false, true),
        (true, true, false, false, true),
        (false, false, true, false, false),
        (true, true, true, false, false),
        (true, false, true, false, true),
        (true, true, false, true, false),
    ] {
        (edge.all_around, edge.closed_run, edge.no_way_around, edge.floating) = (on, closed, no_way, floating);
        assert_eq!(has(&mut edge, "all_around"), shown, "on {on}, closed {closed}, no way {no_way}, floating {floating}");
    }

    for kind in [WeldType::Stud, WeldType::Plug, WeldType::Spot] {
        let mut state = WeldPanelState::default();
        state.pick_type(kind);
        assert!(!has(&mut state, "spots_grouped"), "{kind:?}: none built");
        state.built = std::sync::Arc::from([Told::EvenRow { count: 3, pitch: 35.0 }]);
        assert_eq!(has(&mut state, "spots_grouped"), kind != WeldType::Spot, "{kind:?}");
    }

    let mut butt = WeldPanelState::default();
    butt.pick_type(WeldType::Butt);
    for root in 0..3 {
        butt.root = root;
        assert_eq!(has(&mut butt, "root_height"), root == 1, "root {root}");
    }
}

/// A flare groove on a sketch offers blended toes, as one on parts does.
#[test]
fn a_flare_groove_on_a_sketch_offers_blended_toes_w493() {
    let mut state = WeldPanelState { floating: true, ..WeldPanelState::default() };
    state.pick_type(WeldType::Butt);
    for name in solidcraft_engine::doc::weld::FLARE_GROOVES {
        state.groove = solidcraft_engine::doc::weld::ALL_GROOVES.iter().position(|g| g == name).unwrap();
        assert!(state.blends(), "{name}");
    }
}

/// Each half's height starts at 0.5 mm when "Different shape per half" turns on (#29353), shown in
/// its field; a height typed for a half is kept through the switch going off and on.
#[test]
fn each_half_s_height_starts_at_half_a_millimetre_and_keeps_one_typed() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Accessory, Element};
    #[derive(Default)]
    struct Host(Vec<(String, String, String)>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<crate::tool_form::Field<'_>>) {
            for field in fields {
                if let Element::Accessory(Accessory::Dimension { value, placeholder, .. }) = field.element {
                    self.0.push((field.id.to_string(), value.clone(), placeholder.to_string()));
                }
            }
        }
    }
    let heights = |state: &mut WeldPanelState| {
        let mut host = Host::default();
        show_body(&mut host, state);
        ["h1", "h2"].map(|id| host.0.iter().find(|(f, ..)| f == id).map(|(_, v, p)| (v.clone(), p.clone())))
    };
    let shown = |state: &WeldPanelState| [state.first_height().to_owned(), state.second_height().to_owned()];
    crate::i18n::install();
    let mut state = WeldPanelState { advanced_open: true, face: Face::Convex, ..WeldPanelState::default() };
    state.different_halves = true;
    let half = Some((String::new(), "0.5".to_owned()));
    assert_eq!(heights(&mut state), [half.clone(), half]);
    assert_eq!(shown(&state), ["0.5", "0.5"]);
    state.size.h2 = "0.8".into();
    state.different_halves = false;
    assert_eq!(heights(&mut state), [None, None]);
    state.different_halves = true;
    assert_eq!(heights(&mut state)[1], Some(("0.8".to_owned(), "0.5".to_owned())));
    assert_eq!(shown(&state), ["0.5", "0.8"]);
}

/// A flat half has no height: its height field is greyed out while that half's face is flat.
#[test]
fn a_flat_half_s_height_is_greyed_out() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    #[derive(Default)]
    struct Host(Vec<(String, bool)>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<crate::tool_form::Field<'_>>) {
            self.0.extend(fields.into_iter().map(|field| (field.id.to_string(), field.enabled)));
        }
    }
    let enabled = |state: &mut WeldPanelState| {
        let mut host = Host::default();
        show_body(&mut host, state);
        ["h1", "h2"].map(|id| host.0.iter().find(|(f, _)| f == id).map(|&(_, on)| on))
    };
    crate::i18n::install();
    let mut state =
        WeldPanelState { advanced_open: true, different_halves: true, face: Face::Convex, face2: Face::Flat, ..WeldPanelState::default() };
    assert_eq!(enabled(&mut state), [Some(true), Some(false)]);
    (state.face, state.face2) = (Face::Flat, Face::Concave);
    assert_eq!(enabled(&mut state), [Some(false), Some(true)]);
}

/// Switching "Different shape per half" on starts the second half as the first, so the symbol
/// keeps its contour until the second half is set.
#[test]
fn the_second_half_starts_as_the_first_when_switched_on() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::Element;
    struct SwitchOn;
    impl ToolBody for SwitchOn {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<crate::tool_form::Field<'_>>) {
            for field in fields {
                if let ("different_halves", Element::Toggle(_, on)) = (field.id, field.element) {
                    *on = true;
                }
            }
        }
    }
    crate::i18n::install();
    let mut state = WeldPanelState { advanced_open: true, face: Face::Concave, face2: Face::Flat, ..WeldPanelState::default() };
    show_body(&mut SwitchOn, &mut state);
    assert!(state.different_halves);
    assert_eq!(state.face2, Face::Concave);
    assert!(symbol::record(&state).unwrap().arrow_side.unwrap().contour.is_some(), "equal halves keep the contour");
    state.face2 = Face::Flat;
    show_body(&mut SwitchOn, &mut state);
    assert_eq!(state.face2, Face::Flat, "set while on: kept");
}

/// Item 18 (ruling 18 Dec): an inch design's panel reads, shows and sends its boxes in inches: a
/// bare 0.5 is 12.7 mm, a written unit is kept, a span's mm key gets the unit written, the
/// starting sizes are round inches, and a mm design's panel is as it was.
#[test]
fn an_inch_panel_reads_and_sends_its_boxes_in_inches() {
    let mut state = WeldPanelState::default();
    assert_eq!((state.mm("3"), state.sent("3"), state.shown(3.0)), (Some(3.0), "3".to_owned(), "3".to_owned()), "mm design unchanged");
    state.in_unit(("in".into(), 25.4), |mm| format!("{}", (crate::ui_kit::parse_number(mm).unwrap_or(0.0) / 25.4 * 10.0).round() / 10.0));
    assert_eq!(state.mm("0.5"), Some(12.7));
    assert_eq!(state.mm("10 mm"), Some(10.0), "a written unit is kept");
    assert_eq!(state.shown(12.7), "0.5");
    assert_eq!(state.sent("0.5"), "0.5 in");
    assert_eq!(state.sent("L/2"), "L/2", "an expression goes as typed");
    assert_eq!((state.size.a.as_str(), state.span_length.as_str()), ("0.1", "0.4"), "starting sizes in inches");
    assert_eq!(state.span_pitch, "1.6", "the pitch from the length and the gap");
}

/// B5-U7, B5-U8: every weld type's boxes open at round sizes of the design's unit, not at the
/// millimetres' numbers, and the leg is that of the throat. By hand, to a tenth of an inch:
/// 3 mm is 0.1 and its leg 0.1 x 1.414214 = 0.141421; 5 mm is 0.2, 40 mm 1.6, 6 mm 0.2.
#[test]
fn an_inch_panel_opens_every_type_at_inch_sizes() {
    let mut state = WeldPanelState::default();
    state.in_unit(("in".into(), 25.4), |mm| format!("{}", (crate::ui_kit::parse_number(mm).unwrap_or(0.0) / 25.4 * 10.0).round() / 10.0));
    assert_eq!((state.size.a.as_str(), state.size.z.as_str()), ("0.1", "0.141421"));
    state.size.a = "0.3".into();
    state.pick_type(WeldType::Tack);
    assert_eq!((state.size.l.as_str(), state.size.e.as_str()), ("0.2", "1.6"));
    state.pick_type(WeldType::Spot);
    assert_eq!((state.size.d.as_str(), state.size.l.as_str()), ("0.2", ""));
    state.pick_type(WeldType::Seam);
    assert_eq!(state.size.w, "0.2");
    state.pick_type(WeldType::Fillet);
    assert_eq!(state.size.a, "0.3", "a type shown before keeps what was typed");
    // a metric panel opens as it did
    let mut state = WeldPanelState::default();
    state.pick_type(WeldType::Tack);
    assert_eq!((state.size.l.as_str(), state.size.e.as_str()), ("5", "40"));
    state.pick_type(WeldType::Spot);
    assert_eq!(state.size.d, "5.0");
}

/// W474: with every size box empty, each box shows the size that is built, in a design in mm and in one in
/// inches: 3 mm is 0.11811 in, and its leg 3 x 1.414214 = 4.2426 mm, 0.167 in. An inch design built an
/// empty depth, greyed 0.118110, as 3 in. A value left out of the request is the builder's own (a face 1
/// high, toes run out over 2, one layer, the mitre's toes 4 apart).
#[test]
fn an_empty_size_box_shows_what_is_built_in_mm_and_in_inches() {
    use crate::dialogs::{Dialog, Kind};
    type Sizes = &'static [(&'static str, f64)];
    type Set = fn(&mut WeldPanelState);
    let cases: [(WeldType, Set, Sizes, Sizes); 16] = [
        (WeldType::Fillet, |s| (s.face, s.blend_toes) = (Face::Convex, true), &[("a", 3.0), ("h", 1.0), ("o", 2.0)], &[("a", 3.0)]),
        (WeldType::Fillet, |s| s.size_by_leg = true, &[("z", 4.2426)], &[("a", 3.0)]),
        (WeldType::Fillet, |s| s.unequal_legs = true, &[("z1", 4.2426), ("z2", 4.2426)], &[("a", 3.0)]),
        (
            WeldType::Butt,
            |s| (s.face, s.blend_toes, s.partial_penetration) = (Face::Convex, true, true),
            &[("h", 1.0), ("o", 2.0), ("s", 3.0)],
            &[("h", 1.0), ("s", 3.0)],
        ),
        (WeldType::Butt, |s| (s.face, s.mitre_joint) = (Face::Convex, true), &[("h", 1.0), ("w", 4.0)], &[("h", 1.0)]),
        // (a V's plates 10 thick, a square groove's 6: `basic_depth`)
        (WeldType::Butt, |s| (s.floating, s.groove) = (true, groove("v")), &[("t", 10.0)], &[("h", 1.0), ("t", 10.0)]),
        (WeldType::Butt, |s| (s.floating, s.groove) = (true, groove("square")), &[("t", 6.0)], &[("h", 1.0), ("t", 6.0)]),
        (WeldType::Edge, |s| s.face = Face::Concave, &[("h", 1.0)], &[]),
        (WeldType::Seam, |_| {}, &[("w", 6.0)], &[("w", 6.0)]),
        (WeldType::Spot, |_| {}, &[("d", 5.0)], &[("d", 5.0)]),
        (WeldType::Stud, |_| {}, &[("d", 5.0)], &[("d", 5.0)]),
        (WeldType::Plug, |s| s.face = Face::Convex, &[("h", 1.0)], &[]),
        (WeldType::Surfacing, |s| s.surfacing_rows = true, &[("t", 3.0), ("n", 1.0), ("w", 10.0)], &[("t", 3.0), ("w", 10.0)]),
        (WeldType::Tack, |s| s.tack_mode = 0, &[("l", 5.0), ("e", 40.0)], &[("l", 5.0), ("e", 40.0)]),
        (WeldType::Tack, |s| s.tack_mode = 1, &[("l", 5.0), ("n", 4.0)], &[("l", 5.0), ("n", 4.0)]),
        (WeldType::Tack, |s| s.tack_mode = 2, &[("l", 5.0)], &[("l", 5.0)]),
    ];
    let emptied = |state: &mut WeldPanelState| {
        let SizeValues { a, z, z1, z2, h, h1, h2, s, d, n, l, e, t, w, o } = &mut state.size;
        for text in [a, z, z1, z2, h, h1, h2, s, d, n, l, e, t, w, o, &mut state.overlap] {
            text.clear();
        }
    };
    let app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    for unit in [("mm", 1.0), ("in", 25.4)] {
        // half a thousandth, the places a leg is written with
        let near = |got: f64, want: f64| (got - want).abs() <= 0.000_51 * unit.1;
        for (kind, set, shown, sent) in cases {
            let what = format!("{kind:?}, {}", unit.0);
            let mut dialog = Dialog::for_command(&app, "weld.create").unwrap();
            let Kind::Weld(weld) = &mut dialog.kind else { panic!("{what}") };
            weld.panel.pick_type(kind);
            weld.panel.unit = (unit.0.into(), unit.1);
            emptied(&mut weld.panel);
            set(&mut weld.panel);
            let letters = weld.panel.size_letters();
            let empty = sections::size::stand_ins(&weld.panel, &letters);
            for (key, want) in shown {
                let text = letters.iter().zip(&empty).find(|(letter, _)| *letter == key).map(|(_, text)| text.clone()).unwrap();
                // (as weld.create would read the number, were it typed)
                let got = text.parse::<f64>().unwrap() * if *key == "n" { 1.0 } else { unit.1 };
                assert!(near(got, *want), "{what}: {key} shows {text}, {want} mm is built");
            }
            let size = crate::dialogs_weld::request(&dialog).unwrap()["size"].clone();
            assert_eq!(size.as_object().unwrap().len(), sent.len(), "{what}: {size}");
            for (key, want) in sent {
                let value = &size[*key];
                let got = match value.as_str() {
                    Some(text) => text.strip_suffix(" mm").and_then(|mm| mm.parse().ok()),
                    None => value.as_f64().map(|v| v * if *key == "n" { 1.0 } else { unit.1 }),
                };
                assert!(got.is_some_and(|got| near(got, *want)), "{what}: {key} is sent as {value}, not {want} mm");
            }
        }
    }
    // the other side's own weld too
    let mut dialog = crate::dialogs_weld::WeldDialog::default();
    dialog.panel.unit = ("in".into(), 25.4);
    dialog.panel.both_sides = true;
    let mut other = dialog.panel.clone();
    other.pick_type(WeldType::Butt);
    emptied(&mut other);
    other.partial_penetration = true;
    dialog.panel.other = Some(Box::new(other));
    let sent = crate::dialogs_weld::params(&dialog).unwrap();
    assert_eq!(sent["other_side"]["size"], serde_json::json!({"h": "1 mm", "s": "3 mm"}));
}

/// The place of the groove `name` in the document's list.
fn groove(name: &str) -> usize {
    solidcraft_engine::doc::weld::ALL_GROOVES.iter().position(|groove| *groove == name).unwrap()
}

/// B5-13 in the panel: fractions and sums are inches in an inch design, sent as such to the keys
/// read in mm (1/2 in is 12.7 mm, 1/2 + 1/4 in 19.05).
#[test]
fn an_inch_panel_reads_fractions_and_sums_in_inches() {
    let state = WeldPanelState { unit: ("in".into(), 25.4), ..WeldPanelState::default() };
    let near = |got: Option<f64>, mm: f64| assert!(got.is_some_and(|v| (v - mm).abs() < 1e-9), "{got:?} is not {mm} mm");
    near(state.mm("1/2"), 12.7);
    near(state.mm("1/2 + 1/4"), 19.05);
    near(state.mm("1/2 in"), 12.7);
    assert_eq!((state.mm("L/2"), state.sent("1/2")), (None, "1/2 in".to_owned()));
    near(state.sent("1/2 + 1/4").strip_suffix(" mm").and_then(|v| v.parse().ok()), 19.05);
    // half a millimetre stands in for an empty half's height; 0.5 typed is half an inch
    let mut dialog = crate::dialogs_weld::WeldDialog::default();
    dialog.panel.unit = ("in".into(), 25.4);
    (dialog.panel.different_halves, dialog.panel.face, dialog.panel.face2) = (true, Face::Convex, Face::Convex);
    let size = crate::dialogs_weld::params(&dialog).unwrap()["size"].clone();
    assert_eq!((size["h"].as_str(), size["h2"].as_str()), (Some("0.5 mm"), Some("0.5 mm")));
    dialog.panel.size.h1 = "0.5".into();
    let size = crate::dialogs_weld::params(&dialog).unwrap()["size"].clone();
    assert_eq!((size["h"].as_str(), size["h2"].as_str()), (Some("0.5"), Some("0.5")));
}
