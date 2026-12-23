use crate::test_support::*;
use crate::*;

use solidcraft_theme::Tokens;
use solidcraft_ui_registry as registry;

const ITEMS: [InfoItem<'static>; 6] = [
    InfoItem { group: "Design Properties", token: "(Part Number)", value: "BR-104" },
    InfoItem { group: "Design Properties", token: "(Material)", value: "Steel" },
    InfoItem { group: "Drawing and sheet", token: "(Sheet)", value: "1 of 2" },
    InfoItem { group: "Model", token: "(Mass)", value: "2.4 kg" },
    InfoItem { group: "User", token: "(Width)", value: "40 mm" },
    InfoItem { group: "User", token: "(Height)", value: "20 mm" },
];

/// What one frame gave: the window's action and the token picked, if any.
struct Frame {
    action: Action,
    picked: Option<String>,
}

/// One frame of a kit window holding a toolbar row `row_width` wide: a 160 wide tool at its start,
/// then Design Info at its end, opening leftward into the room between them. `floor`, when given,
/// is the line the tree stays above.
fn window_frame(ctx: &egui::Context, events: Vec<egui::Event>, row_width: f32, items: &[InfoItem<'_>], floor: Option<f32>) -> Frame {
    registry::clear_handles();
    let mut frame = Frame { action: Action::None, picked: None };
    raw_frame(
        ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))),
            focused: true,
            events,
            ..Default::default()
        },
        |ui| {
            frame.action = Window::new(egui::Id::unique("design_info_window"), "settings", "Text")
                .actions("OK", "Cancel", None)
                .show(ui.ctx(), true, |ui| {
                    let height = Tokens::get().control_height;
                    ui.allocate_ui_with_layout(egui::vec2(row_width, height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_width(row_width);
                        let tool = ui.add_sized(egui::vec2(160.0, height), egui::Button::new("Tool"));
                        registry::publish_rect("tool", tool.rect);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            registry::publish_rect(
                                "row_end",
                                egui::Rect::from_min_size(egui::pos2(ui.max_rect().right(), ui.max_rect().top()), egui::Vec2::ZERO),
                            );
                            let info = DesignInfo::new("info", items);
                            let info = match floor {
                                Some(floor) => info.floor(floor),
                                None => info,
                            };
                            frame.picked = info.show(ui);
                        });
                    });
                    ui.add_space(400.0);
                })
                .1;
        },
    );
    frame
}

fn settle(ctx: &egui::Context, row_width: f32, items: &[InfoItem<'_>], floor: Option<f32>) {
    for _ in 0..4 {
        window_frame(ctx, Vec::new(), row_width, items, floor);
    }
}

/// Click Design Info and let the field ease open (the animation is under a third of a second).
fn open(ctx: &egui::Context, row_width: f32, items: &[InfoItem<'_>], floor: Option<f32>) {
    let at = registry::handle_at("info").expect("the closed button");
    window_frame(ctx, pointer(at, true), row_width, items, floor);
    window_frame(ctx, pointer(at, false), row_width, items, floor);
    for _ in 0..30 {
        window_frame(ctx, Vec::new(), row_width, items, floor);
    }
}

fn shown_rows() -> Vec<usize> {
    let mut rows: Vec<usize> = registry::rects("info:row:").iter().filter_map(|(name, _)| name.strip_prefix("info:row:")?.parse().ok()).collect();
    rows.sort_unstable();
    rows
}

/// Closed, Design Info is a button; a click opens a search field with the grouped tree under it,
/// every item shown. Typing filters the tree to what matches, by token or value, and the count says
/// how many of all are shown.
#[test]
fn it_opens_into_a_search_that_filters_the_tree() {
    let ctx = context();
    settle(&ctx, 900.0, &ITEMS, None);
    assert!(registry::rect_of("info:search").is_none() && registry::rect_of("info:tree").is_none(), "closed at first");
    open(&ctx, 900.0, &ITEMS, None);
    assert!(registry::rect_of("info:search").is_some() && registry::rect_of("info:tree").is_some());
    assert_eq!(shown_rows(), vec![0, 1, 2, 3, 4, 5]);
    assert_eq!((registry::count_of("info:shown"), registry::count_of("info:total")), (Some(6.0), Some(6.0)));
    // The field has the keyboard: typed text goes into it.
    window_frame(&ctx, vec![egui::Event::Text("kg".into())], 900.0, &ITEMS, None);
    window_frame(&ctx, Vec::new(), 900.0, &ITEMS, None);
    assert_eq!(shown_rows(), vec![3], "kg matches the Mass's value only");
    assert_eq!((registry::count_of("info:shown"), registry::count_of("info:total")), (Some(1.0), Some(6.0)));
}

/// Escape with Design Info open closes Design Info only: the window stays open. The next Escape
/// closes the window.
#[test]
fn escape_closes_design_info_not_the_window() {
    let ctx = context();
    settle(&ctx, 900.0, &ITEMS, None);
    open(&ctx, 900.0, &ITEMS, None);
    let frame = window_frame(&ctx, key(egui::Key::Escape), 900.0, &ITEMS, None);
    assert_eq!(frame.action, Action::None, "the window stays open");
    window_frame(&ctx, Vec::new(), 900.0, &ITEMS, None);
    assert!(registry::rect_of("info:tree").is_none() && registry::rect_of("info:search").is_none(), "Design Info closed");
    assert!(registry::handle_at("info").is_some(), "back to its button");
    let frame = window_frame(&ctx, key(egui::Key::Escape), 900.0, &ITEMS, None);
    assert_eq!(frame.action, Action::Cancel, "closed, Escape is the window's");
}

/// Open, the field grows from Design Info's end into the room the row leaves it, never over the last
/// tool: on a wide row up to its own most (300), on a narrow one only as far as the tool's end.
#[test]
fn the_open_field_never_overlaps_the_last_tool() {
    for row_width in [900.0, 420.0, 330.0] {
        let ctx = context();
        settle(&ctx, row_width, &ITEMS, None);
        open(&ctx, row_width, &ITEMS, None);
        let tool = registry::rect_of("tool").unwrap();
        let field = registry::rect_of("info:search").unwrap();
        let end = registry::rect_of("row_end").unwrap().left();
        assert!(field.left() >= tool.right() - 0.5, "{row_width}: the field {field:?} is clear of the tool {tool:?}");
        assert!((field.right() - end).abs() <= 0.5, "{row_width}: it grows from the row's end: {field:?} {end}");
        assert!(field.width() <= 300.5, "{row_width}: at most 300: {field:?}");
        if row_width >= 900.0 {
            assert!(field.width() >= 299.5, "a wide row lets it open fully: {field:?}");
        }
    }
}

/// A pick gives its token to the caller and closes Design Info.
#[test]
fn a_pick_gives_its_token_and_closes() {
    let ctx = context();
    settle(&ctx, 900.0, &ITEMS, None);
    open(&ctx, 900.0, &ITEMS, None);
    let at = registry::handle_at("info:row:4").unwrap();
    window_frame(&ctx, pointer(at, true), 900.0, &ITEMS, None);
    let frame = window_frame(&ctx, pointer(at, false), 900.0, &ITEMS, None);
    assert_eq!(frame.picked.as_deref(), Some("(Width)"));
    assert_eq!(frame.action, Action::None);
    window_frame(&ctx, Vec::new(), 900.0, &ITEMS, None);
    assert!(registry::rect_of("info:tree").is_none(), "closed after a pick");
}

/// The tree stays above its floor (the window body's bottom edge): a long list scrolls instead.
#[test]
fn the_tree_stays_above_its_floor() {
    let names: Vec<String> = (0..60).map(|n| format!("(P{n})")).collect();
    let many: Vec<InfoItem<'_>> = names.iter().map(|token| InfoItem { group: "User", token, value: "1 mm" }).collect();
    let ctx = context();
    settle(&ctx, 900.0, &many, None);
    let floor = registry::rect_of("info").unwrap().bottom() + 260.0;
    settle(&ctx, 900.0, &many, Some(floor));
    open(&ctx, 900.0, &many, Some(floor));
    let tree = registry::rect_of("info:tree").unwrap();
    assert!(tree.bottom() <= floor + 0.5, "the tree {tree:?} stays above {floor}");
    // Every row has its place; the rows past the tree's bottom are clipped, to scroll to.
    let rows = registry::rects("info:row:");
    assert_eq!(rows.len(), many.len());
    let inside = rows.iter().filter(|(_, r)| r.bottom() <= tree.bottom() + 0.5).count();
    assert!(inside > 0 && inside < many.len(), "{inside} of {} rows fit; the rest scroll", many.len());
}

/// With thousands of parameters only the rows in sight are laid out, and Up still reaches the last one: it
/// is drawn, in sight, and picked by Enter.
#[test]
fn only_the_rows_in_sight_of_a_long_list_are_laid_out() {
    let names: Vec<String> = (0..5_000).map(|n| format!("(P{n})")).collect();
    let many: Vec<InfoItem<'_>> = names.iter().map(|token| InfoItem { group: "User", token, value: "1 mm" }).collect();
    let ctx = context();
    settle(&ctx, 900.0, &many, None);
    open(&ctx, 900.0, &many, None);
    assert_eq!(shown_rows().len(), many.len(), "every row has its place");
    let texts = |ctx: &egui::Context| {
        let output = raw_frame(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))),
                focused: true,
                ..Default::default()
            },
            |ui| {
                Window::new(egui::Id::unique("design_info_window"), "settings", "Text").actions("OK", "Cancel", None).show(ui.ctx(), true, |ui| {
                    let height = Tokens::get().control_height;
                    ui.allocate_ui_with_layout(egui::vec2(900.0, height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_width(900.0);
                        ui.add_sized(egui::vec2(160.0, height), egui::Button::new("Tool"));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| DesignInfo::new("info", &many).show(ui));
                    });
                    ui.add_space(400.0);
                });
            },
        );
        text_shapes(&output).filter(|text| text.galley.text().starts_with("(P")).count()
    };
    let laid_out = texts(&ctx);
    assert!((1..100).contains(&laid_out), "{laid_out} of 5000 rows laid out");
    window_frame(&ctx, key(egui::Key::ArrowUp), 900.0, &many, None);
    for _ in 0..30 {
        window_frame(&ctx, Vec::new(), 900.0, &many, None);
    }
    let (last, tree) = (registry::rect_of("info:highlight").expect("the last row"), registry::rect_of("info:tree").unwrap());
    assert!(tree.contains(last.center()), "scrolled into sight: {last:?} in {tree:?}");
    assert_eq!(window_frame(&ctx, key(egui::Key::Enter), 900.0, &many, None).picked.as_deref(), Some("(P4999)"));
}

/// Down and Up move a highlight through the shown rows, and Enter picks it; with none highlighted,
/// Enter picks the first match of what was typed. Neither key reaches the window.
#[test]
fn up_down_and_enter_pick_from_the_tree() {
    let ctx = context();
    settle(&ctx, 900.0, &ITEMS, None);
    open(&ctx, 900.0, &ITEMS, None);
    for _ in 0..3 {
        window_frame(&ctx, key(egui::Key::ArrowDown), 900.0, &ITEMS, None);
    }
    window_frame(&ctx, key(egui::Key::ArrowUp), 900.0, &ITEMS, None);
    window_frame(&ctx, Vec::new(), 900.0, &ITEMS, None);
    assert_eq!(registry::rect_of("info:highlight"), registry::rect_of("info:row:1"), "down 3, up 1: the second row");
    let frame = window_frame(&ctx, key(egui::Key::Enter), 900.0, &ITEMS, None);
    assert_eq!((frame.picked.as_deref(), frame.action), (Some("(Material)"), Action::None));
    // Typed, then Enter at once: the first match.
    settle(&ctx, 900.0, &ITEMS, None);
    open(&ctx, 900.0, &ITEMS, None);
    window_frame(&ctx, vec![egui::Event::Text("mm".into())], 900.0, &ITEMS, None);
    let frame = window_frame(&ctx, key(egui::Key::Enter), 900.0, &ITEMS, None);
    assert_eq!((frame.picked.as_deref(), frame.action), (Some("(Width)"), Action::None));
}

/// A click outside the field and the tree closes Design Info, picking nothing.
#[test]
fn a_click_outside_closes_it() {
    let ctx = context();
    settle(&ctx, 900.0, &ITEMS, None);
    open(&ctx, 900.0, &ITEMS, None);
    let at = registry::rect_of("tool").unwrap().center();
    window_frame(&ctx, pointer(at, true), 900.0, &ITEMS, None);
    let frame = window_frame(&ctx, pointer(at, false), 900.0, &ITEMS, None);
    assert!(frame.picked.is_none());
    window_frame(&ctx, Vec::new(), 900.0, &ITEMS, None);
    assert!(registry::rect_of("info:tree").is_none() && registry::rect_of("info:search").is_none());
}

/// The closed button says what it is to screen readers: "Design Info".
#[test]
fn the_button_says_what_it_is() {
    let ctx = context();
    ctx.enable_accesskit();
    settle(&ctx, 900.0, &ITEMS, None);
    let at = registry::handle_at("info").unwrap();
    window_frame(&ctx, pointer(at, true), 900.0, &ITEMS, None);
    registry::clear_handles();
    let output = raw_frame(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))),
            focused: true,
            events: pointer(at, false),
            ..Default::default()
        },
        |ui| {
            Window::new(egui::Id::unique("design_info_window"), "settings", "Text").actions("OK", "Cancel", None).show(ui.ctx(), true, |ui| {
                let height = Tokens::get().control_height;
                ui.allocate_ui_with_layout(egui::vec2(900.0, height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_width(900.0);
                    ui.add_sized(egui::vec2(160.0, height), egui::Button::new("Tool"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| DesignInfo::new("info", &ITEMS).show(ui));
                });
                ui.add_space(400.0);
            });
        },
    );
    let clicked = output.platform_output.events.iter().find_map(|event| match event {
        egui::output::OutputEvent::Clicked(info) => Some(info.clone()),
        _ => None,
    });
    let clicked = clicked.expect("a click says what was clicked");
    assert_eq!((clicked.role, clicked.label.as_deref()), (egui::Role::Button, Some("Design Info")));
}

/// Another popup opening (a dropdown elsewhere in the window) closes Design Info: egui keeps one
/// popup open at a time, and Design Info's open state is that popup.
#[test]
fn another_popup_opening_closes_it() {
    let ctx = context();
    settle(&ctx, 900.0, &ITEMS, None);
    open(&ctx, 900.0, &ITEMS, None);
    assert!(registry::rect_of("info:tree").is_some());
    egui::Popup::open_id(&ctx, egui::Id::unique("another dropdown"));
    window_frame(&ctx, Vec::new(), 900.0, &ITEMS, None);
    assert!(registry::rect_of("info:tree").is_none() && registry::rect_of("info:search").is_none(), "closed by the other popup");
    assert!(egui::Popup::is_id_open(&ctx, egui::Id::unique("another dropdown")), "the other popup stays open");
}
