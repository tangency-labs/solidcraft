use crate::test_support::*;
use crate::*;

fn key(key: egui::Key, shift: bool) -> Vec<egui::Event> {
    let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
    vec![
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
        egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
    ]
}

fn typed(text: &str) -> Vec<egui::Event> {
    vec![egui::Event::Text(text.to_owned())]
}

/// A form of a text box, a value (expression) box, a number box and a table cell, Tab-ordered.
struct Form {
    ctx: egui::Context,
    text: String,
    value: String,
    number: f64,
    cell: String,
    rects: [egui::Rect; 4],
}

impl Form {
    fn new() -> Self {
        let ctx = context();
        install_keyboard_focus(&ctx);
        let mut form =
            Self { ctx, text: "Bracket".into(), value: "12 mm".into(), number: 40.0, cell: "width".into(), rects: [egui::Rect::NOTHING; 4] };
        form.frame(Vec::new());
        form
    }

    /// One frame with `events`, then two quiet ones for the focus to settle.
    fn frame(&mut self, events: Vec<egui::Event>) {
        for events in [events, Vec::new(), Vec::new()] {
            let input = egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                ..Default::default()
            };
            let (text, value, number, cell, rects) = (&mut self.text, &mut self.value, &mut self.number, &mut self.cell, &mut self.rects);
            raw_frame(&self.ctx, input, |ui| {
                ui.set_width(280.0);
                scope(ui, |ui| {
                    rects[0] = text_field_reserving(ui, text, "Name", 0.0).1.rect;
                    rects[1] = text_field_reserving(ui, value, "Value", 0.0).1.rect;
                    rects[2] = number_field(ui, number, 0.0..=100.0, 1.0, "").rect;
                    rects[3] = cell_editor(ui, egui::Id::unique("form cell"), cell, "", false).rect;
                });
            });
        }
    }
}

/// #24656: the app's logic, run alone for a control request, keeps the input method on while a
/// text box has the focus, so a word being composed is not dropped; with none focused it stays off.
#[test]
fn logic_alone_keeps_the_input_method_of_a_focused_text_box() {
    let logic_alone = |ctx: &egui::Context| ctx.run_logic(&egui::RawInput::default(), install_keyboard_focus).platform_output.ime;
    let mut f = Form::new();
    assert_eq!(logic_alone(&f.ctx), None, "no box focused: the input method stays off");
    f.frame(key(egui::Key::Tab, false));
    assert!(logic_alone(&f.ctx).is_some(), "the focused text box keeps the input method on");
    assert!(logic_alone(&f.ctx).is_some(), "and through every control request");
    f.frame(key(egui::Key::Escape, false));
    assert_eq!(logic_alone(&f.ctx), None, "the box let go: the input method is off again");
}

/// The chat composer and report description must keep both committed Japanese text and an
/// unfinished composition across repeated logic-only polls (#25081).
#[test]
fn chat_and_report_keep_japanese_composition_across_logic_polls() {
    fn draw(ctx: &egui::Context, text: &mut String, report: bool, events: Vec<egui::Event>, focus: bool) {
        raw_frame(ctx, egui::RawInput { events, ..Default::default() }, |ui| {
            let id = egui::Id::unique("japanese draft");
            let response = if report { text_area(ui, "Description", id, text, 5, 24_000) } else { assistant_input(ui, id, text, "Message") };
            if focus {
                response.request_focus();
            }
        });
    }
    for report in [false, true] {
        let ctx = context();
        install_keyboard_focus(&ctx);
        let mut text = String::new();
        draw(&ctx, &mut text, report, Vec::new(), true);
        draw(&ctx, &mut text, report, typed("説明："), false);
        let preedit = |text: &str| vec![egui::Event::Ime(egui::ImeEvent::Preedit { text: text.into(), active_range_chars: None })];
        draw(&ctx, &mut text, report, preedit("にほん"), false);
        assert_eq!(text, "説明：にほん");
        for _ in 0..4 {
            let output = ctx.run_logic(&egui::RawInput::default(), install_keyboard_focus);
            let ime = output.platform_output.ime.expect("polling must not disable the OS input method");
            assert!(!ime.should_interrupt_composition, "polling must not cancel composition");
            draw(&ctx, &mut text, report, Vec::new(), false);
            assert_eq!(text, "説明：にほん", "quiet repaints keep committed and composing text");
        }
        draw(&ctx, &mut text, report, vec![egui::Event::Ime(egui::ImeEvent::Commit("日本".into()))], false);
        assert_eq!(text, "説明：日本", "conversion replaces only the preedit");
    }
}

/// A box that keeps the keyboard asks for it once, not at every frame: asking again restarts the
/// input method and drops the word being composed (#25765).
#[test]
fn a_box_that_keeps_the_keyboard_leaves_the_input_method_alone() {
    for expression in [false, true] {
        let ctx = context();
        let mut text = String::new();
        let mut draw = |events: Vec<egui::Event>| {
            let output = raw_frame(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                if expression {
                    focused_field(ui, &mut text)
                } else {
                    focused_text_field(ui, &mut text, "Name")
                };
            });
            (output.platform_output.ime.map(|ime| ime.should_interrupt_composition), text.clone())
        };
        for _ in 0..3 {
            draw(Vec::new());
        }
        assert_eq!(draw(Vec::new()).0, Some(false), "expression {expression}: the box is not asked for again");
        if expression {
            continue;
        }
        let preedit = vec![egui::Event::Ime(egui::ImeEvent::Preedit { text: "ni".into(), active_range_chars: None })];
        assert_eq!(draw(preedit), (Some(false), "ni".into()), "a word begun");
        assert_eq!(draw(Vec::new()).0, Some(false), "and kept");
        assert_eq!(draw(vec![egui::Event::Ime(egui::ImeEvent::Commit("你".into()))]), (Some(false), "你".into()), "and committed");
        // It still takes the keyboard back from a press elsewhere.
        draw(pointer(egui::pos2(500.0, 400.0), true));
        draw(pointer(egui::pos2(500.0, 400.0), false));
        assert_eq!(draw(typed("a")).1, "你a", "the box keeps the keyboard");
    }
}

/// Tab and Shift+Tab into a text box, a value box, a number box and a table cell select their
/// text, so typing replaces it; a click puts the caret where it lands, as before.
#[test]
fn tab_into_a_text_or_number_box_selects_its_text_and_a_click_does_not() {
    let mut f = Form::new();
    f.frame(key(egui::Key::Tab, false));
    f.frame(typed("Plate"));
    assert_eq!(f.text, "Plate", "Tab into the text box selected it, typing replaced it");
    f.frame(key(egui::Key::Tab, false));
    f.frame(typed("7 mm"));
    assert_eq!(f.value, "7 mm", "Tab into the value box selected it");
    f.frame(key(egui::Key::Tab, false));
    f.frame(typed("25"));
    f.frame(key(egui::Key::Tab, false));
    assert_eq!(f.number, 25.0, "Tab into the number box selected it");
    f.frame(typed("depth"));
    assert_eq!(f.cell, "depth", "Tab into the table cell selected it");
    f.frame(key(egui::Key::Tab, true));
    f.frame(typed("30"));
    f.frame(key(egui::Key::Tab, true));
    assert_eq!(f.number, 30.0, "Shift+Tab back into the number box selected it too");
    // Shift+Tab out of a text box into the one before it.
    let mut f = Form::new();
    f.frame(key(egui::Key::Tab, false));
    f.frame(key(egui::Key::Tab, false));
    f.frame(key(egui::Key::Tab, true));
    f.frame(typed("Plate"));
    assert_eq!((f.text.as_str(), f.value.as_str()), ("Plate", "12 mm"), "Shift+Tab back into the text box selected it");

    // A click at the end of the text box puts the caret there: typing adds to the text.
    let mut f = Form::new();
    let at = egui::pos2(f.rects[1].right() - 4.0, f.rects[1].center().y);
    f.frame(pointer(at, true));
    f.frame(pointer(at, false));
    f.frame(typed("0"));
    assert_eq!(f.value, "12 mm0", "a click keeps the caret where it lands");
}

/// A text editor owns the Escape that blurs it, not the next idle Escape.
#[test]
fn escape_that_blurs_a_text_editor_keeps_keyboard_ownership() {
    let ctx = context();
    install_keyboard_focus(&ctx);
    let mut text = String::from("12 mm");
    let id = egui::Id::unique("escape owner");
    raw_frame(&ctx, egui::RawInput::default(), |ui| {
        ui.add(egui::TextEdit::singleline(&mut text).id(id)).request_focus();
    });
    raw_frame(&ctx, egui::RawInput::default(), |ui| {
        ui.add(egui::TextEdit::singleline(&mut text).id(id));
    });
    assert!(ctx.text_edit_focused());
    raw_frame(&ctx, egui::RawInput { events: key(egui::Key::Escape, false), ..Default::default() }, |ui| {
        assert!(!ctx.egui_wants_keyboard_input());
        assert_eq!(text_edit_escape_owner(&ctx), Some(id));
        assert!(text_edit_owned_escape(&ctx));
        ui.add(egui::TextEdit::singleline(&mut text).id(id));
    });
    raw_frame(&ctx, egui::RawInput { events: key(egui::Key::Escape, false), ..Default::default() }, |ui| {
        assert!(!text_edit_owned_escape(&ctx));
        ui.add(egui::TextEdit::singleline(&mut text).id(id));
    });
}

/// Enter or Shift+Enter in a table cell reports the move; a held key, a Ctrl+Enter or another
/// cell's key does not.
#[test]
fn a_cell_reads_enter_down_shift_enter_up_and_tab_along() {
    let ctx = context();
    let mut seen = Vec::new();
    for (events, focused) in [
        (key(egui::Key::Enter, false), true),
        (key(egui::Key::Enter, true), true),
        (key(egui::Key::Tab, false), true),
        (key(egui::Key::Tab, true), true),
        (key(egui::Key::Enter, false), false),
        (
            vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }],
            true,
        ),
        (vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: true, modifiers: egui::Modifiers::NONE }], true),
    ] {
        raw_frame(&ctx, egui::RawInput { events, ..Default::default() }, |ui| seen.push(cell_key(ui, focused)));
    }
    assert_eq!(seen, [Some(CellKey::Down), Some(CellKey::Up), Some(CellKey::Next), Some(CellKey::Previous), None, None, None]);
}

/// File cards must reveal keyboard focus while their enclosing scroll area is still open.
#[test]
fn file_cards_scroll_into_view_with_tab_and_shift_tab() {
    let ctx = context();
    let mut time = 0.0;
    let mut draw = |events| {
        let mut cards = Vec::new();
        let mut viewport = egui::Rect::NOTHING;
        time += 1.0;
        raw_frame(
            &ctx,
            egui::RawInput {
                events,
                time: Some(time),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 260.0))),
                ..Default::default()
            },
            |ui| {
                let scroll = egui::ScrollArea::vertical().animated(false).show(ui, |ui| {
                    for index in 0..8 {
                        cards.push(FileView::action_tile(
                            ui,
                            &format!("file-card-{index}"),
                            ui.available_width(),
                            "",
                            &format!("Design {index}"),
                            "Sample design",
                            false,
                        ));
                    }
                });
                viewport = scroll.inner_rect;
            },
        );
        (cards, viewport)
    };
    draw(Vec::new());
    draw(Vec::new());
    for shift in [false, true] {
        let order: Vec<usize> = if shift { (0..7).rev().collect() } else { (0..8).collect() };
        for index in order {
            draw(key(egui::Key::Tab, shift));
            draw(Vec::new());
            let (cards, viewport) = draw(Vec::new());
            let card = &cards[index];
            assert!(card.has_focus(), "card {index}, reverse={shift} must have focus");
            assert!(viewport.contains_rect(card.rect), "card {index}, reverse={shift}: {:?} outside {viewport:?}", card.rect);
        }
    }
}

#[test]
fn floating_section_eye_shows_keyboard_focus_and_toggles() {
    let ctx = context();
    install_keyboard_focus(&ctx);
    let item = StatusItem {
        id: "section".into(),
        kind: StatusKind::Visibility(true),
        name: "Section".into(),
        setting: String::new(),
        editable: false,
        has_key: false,
        clear_key: None,
    };
    let draw = |events| {
        let mut action = None;
        let output = raw_frame(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
            action = viewport_status_item(ui, &item, &mut StatusPresentation::default()).1;
        });
        let t = solidcraft_theme::Tokens::get();
        let radius = (t.space_24 - t.space_4) / 2.0 + t.space_2;
        let ring = output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Circle(c) if c.radius == radius && c.stroke.width > 0.0));
        (ring, action)
    };
    assert!(!draw(vec![]).0);
    draw(key(egui::Key::Tab, false));
    assert!(draw(vec![]).0);
    assert_eq!(draw(key(egui::Key::Enter, false)).1, Some(StatusAction::ToggleVisibility(item.id.clone())));
}

/// A form box and a table cell that open and are handed the keyboard (a value opened for
/// editing, a name asked for) select their text, so typing replaces it (T-7754); a caret the code
/// placed itself stays, a box shown all along keeps its caret, and a click into the box still puts
/// the caret where it lands.
#[test]
fn a_box_given_the_keyboard_selects_its_text_unless_its_caret_was_placed() {
    #[derive(Clone, Copy, PartialEq)]
    enum Given {
        Plain,
        Caret,
        Kept,
    }
    fn draw(ctx: &egui::Context, text: &mut String, cell: bool, events: Vec<egui::Event>, give: Option<Given>) -> egui::Rect {
        let id = egui::Id::unique("handed box");
        let mut rect = egui::Rect::NOTHING;
        raw_frame(ctx, egui::RawInput { events, ..Default::default() }, |ui| {
            ui.set_width(280.0);
            let response = if cell { cell_editor(ui, id, text, "", false) } else { crate::fields::buffered_field(ui, id, text, true) };
            rect = response.rect;
            if let Some(given) = give {
                if given != Given::Plain {
                    let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(2))));
                    state.store(ui.ctx(), id);
                }
                if given == Given::Kept {
                    keep_caret(ui.ctx(), id);
                }
                response.request_focus();
            }
        });
        rect
    }
    let quiet = |ctx: &egui::Context, text: &mut String, cell: bool| {
        for _ in 0..3 {
            draw(ctx, text, cell, Vec::new(), None);
        }
    };
    for cell in [false, true] {
        // Handed over with egui's own caret: the text is selected. With a caret placed in the
        // middle, or one kept at the end, the caret stays.
        for (given, start, typed_in, expected) in
            [(Given::Plain, "12mm", "8", "8"), (Given::Caret, "12mm", "0", "120mm"), (Given::Kept, "12", "3", "123")]
        {
            let ctx = context();
            install_keyboard_focus(&ctx);
            let mut text = start.to_owned();
            draw(&ctx, &mut text, cell, Vec::new(), None);
            draw(&ctx, &mut text, cell, Vec::new(), Some(given));
            quiet(&ctx, &mut text, cell);
            draw(&ctx, &mut text, cell, typed(typed_in), None);
            assert_eq!(text, expected, "cell {cell}: typing {typed_in:?} into {start:?}");
        }
        // A box that was there all along and gets the keyboard back keeps its caret.
        let ctx = context();
        install_keyboard_focus(&ctx);
        let mut text = "12".to_owned();
        for _ in 0..10 {
            draw(&ctx, &mut text, cell, Vec::new(), None);
        }
        draw(&ctx, &mut text, cell, Vec::new(), Some(Given::Plain));
        quiet(&ctx, &mut text, cell);
        draw(&ctx, &mut text, cell, typed("3"), None);
        assert_eq!(text, "123", "cell {cell}: a box shown all along keeps its caret");
        // A click at the end puts the caret there.
        let ctx = context();
        install_keyboard_focus(&ctx);
        let mut text = "12".to_owned();
        let rect = draw(&ctx, &mut text, cell, Vec::new(), None);
        let at = egui::pos2(rect.right() - 4.0, rect.center().y);
        draw(&ctx, &mut text, cell, pointer(at, true), None);
        draw(&ctx, &mut text, cell, pointer(at, false), None);
        quiet(&ctx, &mut text, cell);
        draw(&ctx, &mut text, cell, typed("0"), None);
        assert_eq!(text, "120", "cell {cell}: a click keeps the caret where it lands");
    }
}

/// A value box opened, closed with Escape before anything is typed, and opened again selects its
/// text again: egui collapsing the old selection while the box was away is not a caret the code
/// placed, so typing replaces the value ("8", not "12mm8").
#[test]
fn a_box_reopened_after_escape_selects_its_text_again() {
    for cell in [false, true] {
        let ctx = context();
        install_keyboard_focus(&ctx);
        let id = egui::Id::unique("reopened box");
        let mut text = "12mm".to_owned();
        let draw = |text: &mut String, events: Vec<egui::Event>, give: bool| {
            raw_frame(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                ui.set_width(280.0);
                let response = if cell { cell_editor(ui, id, text, "", false) } else { crate::fields::buffered_field(ui, id, text, true) };
                if give {
                    response.request_focus();
                }
            });
        };
        let closed = || {
            for _ in 0..6 {
                raw_frame(&ctx, egui::RawInput::default(), |_| {});
            }
        };
        for round in 0..2 {
            draw(&mut text, Vec::new(), false);
            draw(&mut text, Vec::new(), true);
            for _ in 0..3 {
                draw(&mut text, Vec::new(), false);
            }
            if round == 0 {
                // Escape without typing: the box closes with the value as it was.
                draw(&mut text, key(egui::Key::Escape, false), false);
                assert!(ctx.memory(|m| m.focused()) != Some(id), "cell {cell}: Escape lets the keyboard go");
                closed();
            }
        }
        draw(&mut text, typed("8"), false);
        assert_eq!(text, "8", "cell {cell}: typing into the reopened box replaced the value");
    }
}
