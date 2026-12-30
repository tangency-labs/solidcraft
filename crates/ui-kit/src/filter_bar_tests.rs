use crate::test_support::*;
use crate::*;

use egui::{Pos2, Rect, Ui, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_registry as registry;

fn sample_scope_items() -> Vec<Item> {
    let mut all = Item::action("scope:all", "All", "");
    all.checked = Some(true);
    all.radio = true;
    let mut cat = Item::action("scope:category", "Category", "");
    cat.checked = Some(false);
    cat.radio = true;
    vec![all, cat]
}

fn sample_options(t: &Tokens) -> Vec<PopupOption<'static>> {
    vec![
        PopupOption { text: "alpha", detail: "First entry", kind: "Item", color: t.form_ink },
        PopupOption { text: "beta", detail: "Second entry", kind: "Item", color: t.form_ink },
        PopupOption { text: "gamma", detail: "Third entry", kind: "Item", color: t.form_ink },
    ]
}

fn run_wide_frame(ctx: &egui::Context, events: Vec<egui::Event>, mut add: impl FnMut(&mut Ui)) -> egui::FullOutput {
    raw_frame(
        ctx,
        egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(520.0, 520.0))), events, focused: true, ..Default::default() },
        |ui| {
            registry::clear_handles();
            ui.set_width(360.0);
            scope(ui, &mut add);
        },
    )
}

#[test]
fn search_bar_layout_enforces_spacing_metrics_and_zero_overlap() {
    for dark in [false, true] {
        let t = if dark { Tokens::dark() } else { Tokens::light() };
        let m = SearchBarMetrics::from_tokens(&t);
        let outer = Rect::from_min_size(pos2(12.0, 12.0), vec2(320.0, m.height));

        // Scoped bar with active clear button.
        let scoped = SearchBarLayout::compute(outer, &m, Some(22.0), false, true);
        let mode_rect = scoped.mode_rect.expect("mode segment");
        let mode_text = scoped.mode_text_rect.expect("mode text");
        let chevron = scoped.chevron_rect.expect("chevron");
        let divider_x = scoped.divider_x.expect("divider");
        let clear = scoped.clear_rect.expect("clear button");
        let clear_pill = scoped.clear_pill_rect.expect("clear pill");
        let clear_icon = scoped.clear_icon_rect.expect("clear icon");

        // Exact SearchBarMetrics spacing targets.
        let cat_left = mode_text.left() - outer.left();
        let cat_to_chev = chevron.left() - mode_text.right();
        let chev_to_div = divider_x - chevron.right();
        let div_to_text = scoped.text_rect.left() - (divider_x + m.divider_width);
        let div_center_to_text = scoped.text_rect.left() - (divider_x + m.divider_width * 0.5);
        let trailing_inset = clear.left() - scoped.text_rect.right();

        assert!((8.0..=10.0).contains(&cat_left), "category left inset {cat_left} not in 8..=10");
        assert!((6.0..=8.0).contains(&cat_to_chev), "category-to-chevron {cat_to_chev} not in 6..=8");
        assert!((8.0..=10.0).contains(&chev_to_div), "chevron-to-divider {chev_to_div} not in 8..=10");
        assert!((10.0..=12.0).contains(&div_to_text), "divider-to-text {div_to_text} not in 10..=12");
        assert!((10.0..=12.0).contains(&div_center_to_text), "divider-center-to-text {div_center_to_text} not in 10..=12");
        assert!((8.0..=10.0).contains(&trailing_inset), "trailing inset {trailing_inset} not in 8..=10");

        // Clear hit target 28..=32 pt and visible icon 14..=16 pt.
        assert!((28.0..=32.0).contains(&clear.width()), "clear width {}", clear.width());
        assert!(clear.height() >= 28.0, "clear height {}", clear.height());
        assert!((14.0..=16.0).contains(&clear_icon.width()), "clear icon width {}", clear_icon.width());
        assert!((14.0..=16.0).contains(&clear_icon.height()), "clear icon height {}", clear_icon.height());
        assert!((outer.right() - clear_pill.right() - t.space_4).abs() < 0.01, "hover pill right inset");

        // Zero overlap across every segment.
        assert!(mode_rect.right() <= scoped.editor_rect.left());
        assert!(scoped.editor_rect.left() < scoped.text_rect.left());
        assert!(scoped.text_rect.right() < clear.left());
        assert!(scoped.editor_rect.right() <= clear.left());
        assert!(clear.contains_rect(clear_pill) && clear_pill.contains_rect(clear_icon));

        // Plain search (leading icon, no scope, no clear).
        let plain = SearchBarLayout::compute(outer, &m, None, true, false);
        let icon = plain.search_icon_rect.expect("leading search icon");
        assert_eq!(icon.width(), t.space_14);
        assert_eq!(icon.left() - outer.left(), t.space_10);
        assert_eq!(plain.text_rect.left() - icon.right(), t.space_8);
        assert_eq!(outer.right() - plain.text_rect.right(), t.space_8);

        // Narrow 220 pt container stays finite and non-overlapping.
        let narrow = SearchBarLayout::compute(Rect::from_min_size(Pos2::ZERO, vec2(220.0, m.height)), &m, Some(64.0), false, true);
        assert!(narrow.mode_rect.unwrap().right() <= narrow.editor_rect.left());
        assert!(narrow.text_rect.left() >= narrow.divider_x.unwrap() + 10.0);
        assert!(narrow.text_rect.right() <= narrow.clear_rect.unwrap().left() - 8.0);
    }
}

#[test]
fn inline_search_input_respects_padding_and_focuses_on_margin_click() {
    let ctx = context();
    let id = egui::Id::unique("padded_search_test");
    let items = sample_scope_items();
    let mut query = String::new();
    let mut last_layout = None;

    for text_val in ["", "telemetry"] {
        query = text_val.to_owned();
        let output = run_wide_frame(&ctx, vec![], |ui| {
            let out = FilterSearchBar::new(id, "Search items…").scope(SearchBarScope::new("All", &items)).show(ui, &mut query);
            last_layout = Some(out.layout);
        });
        let layout = last_layout.unwrap();
        let div_x = layout.divider_x.unwrap();
        let expected_str = if text_val.is_empty() { "Search items…" } else { text_val };
        let mut found_x = None;
        for clipped in &output.shapes {
            each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Text(text) = shape
                    && text.galley.text() == expected_str
                {
                    found_x = Some(text.pos.x);
                }
            });
        }
        let x = found_x.unwrap_or_else(|| panic!("missing painted text {expected_str:?}"));
        assert!(x >= div_x + 10.0, "painted {expected_str:?} at x={x} must leave >= 10 pt clearance after divider_x={div_x}");
    }

    // Clicking inside the left padding strip focuses the text input cleanly (no dead margin).
    let layout = last_layout.unwrap();
    let pad_click = pos2(layout.editor_rect.left() + 3.0, layout.editor_rect.center().y);
    assert!(pad_click.x < layout.text_rect.left(), "probe point is inside left padding strip");
    let mut draw = |ui: &mut Ui| {
        FilterSearchBar::new(id, "Search items…").scope(SearchBarScope::new("All", &items)).show(ui, &mut query);
    };
    run_wide_frame(&ctx, pointer(pad_click, true), &mut draw);
    run_wide_frame(&ctx, pointer(pad_click, false), &mut draw);
    assert!(ctx.memory(|m| m.has_focus(id)), "clicking left padding strip must focus search editor");
}

#[test]
fn clear_button_target_icon_accessibility_and_clears_without_closing_parent() {
    let ctx = context();
    ctx.enable_accesskit();
    let id = egui::Id::unique("clear_btn_test");
    let mut query = "telemetry".to_owned();
    let mut cleared = false;
    let mut parent_closed = false;
    let mut clear_rect = Rect::NOTHING;
    let mut clear_icon_rect = Rect::NOTHING;

    let draw = |ui: &mut Ui, query: &mut String, cleared: &mut bool, parent_closed: &mut bool, clear_rect: &mut Rect, clear_icon_rect: &mut Rect| {
        let out = FilterSearchBar::new(id, "Search…")
            .clear_tooltip("Clear filter")
            .targets(SearchBarTargets { clear: Some("test:search:clear"), ..Default::default() })
            .show(ui, query);
        *cleared |= out.cleared;
        if let Some(r) = out.layout.clear_rect {
            *clear_rect = r;
        }
        if let Some(r) = out.layout.clear_icon_rect {
            *clear_icon_rect = r;
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            *parent_closed = true;
        }
    };

    let output = run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query, &mut cleared, &mut parent_closed, &mut clear_rect, &mut clear_icon_rect));
    assert!((28.0..=32.0).contains(&clear_rect.width()), "clear target width {:?}", clear_rect);
    assert!(clear_rect.height() >= 28.0, "clear target height {:?}", clear_rect);
    assert!((14.0..=16.0).contains(&clear_icon_rect.width()), "clear icon width {:?}", clear_icon_rect);
    assert!((14.0..=16.0).contains(&clear_icon_rect.height()), "clear icon height {:?}", clear_icon_rect);
    let nodes = &output.platform_output.accesskit_update.as_ref().unwrap().nodes;
    assert!(
        nodes.iter().any(|(_, node)| node.role() == egui::accesskit::Role::Button && node.label() == Some("Clear filter")),
        "clear button must expose accessible Button role and label"
    );

    let target = registry::rect_of("test:search:clear").unwrap().center();
    run_wide_frame(&ctx, pointer(target, true), |ui| draw(ui, &mut query, &mut cleared, &mut parent_closed, &mut clear_rect, &mut clear_icon_rect));
    run_wide_frame(&ctx, pointer(target, false), |ui| draw(ui, &mut query, &mut cleared, &mut parent_closed, &mut clear_rect, &mut clear_icon_rect));
    assert!(cleared, "clicking clear button emits cleared");
    assert!(query.is_empty(), "clicking clear button clears query");
    assert!(!parent_closed, "clicking clear button must not close parent dialog");
    assert!(ctx.memory(|m| m.has_focus(id)), "clearing restores focus to the search input");
}

#[test]
fn popup_list_press_before_blur_and_release_no_double_pick() {
    let ctx = context();
    let t = Tokens::get();
    let options = sample_options(&t);
    let id = egui::Id::unique("popup_press_test");
    let popup_id = id.with("popup");
    let mut query = String::new();
    let mut picks = Vec::new();

    let draw = |ui: &mut Ui, query: &mut String, picks: &mut Vec<usize>| {
        let out = FilterSearchBar::new(id, "Search…").suggestions(SearchBarSuggestions::new(popup_id, &options)).show(ui, query);
        if let Some(idx) = out.suggestion_picked {
            picks.push(idx);
        }
    };

    run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query, &mut picks));
    ctx.memory_mut(|m| m.request_focus(id));
    for _ in 0..3 {
        run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query, &mut picks));
    }
    assert!(PopupList::is_open_for(&ctx, id));
    let rows = ctx.data(|d| d.get_temp::<Vec<Rect>>(popup_id.with("rows"))).unwrap();
    assert_eq!(rows.len(), 3);
    let target = rows[1].center();

    // Pointer press selects immediately before blur can tear down the popup.
    run_wide_frame(&ctx, pointer(target, true), |ui| draw(ui, &mut query, &mut picks));
    assert_eq!(picks, vec![1], "first press must select row 1");
    assert!(ctx.memory(|m| m.has_focus(id)), "editor focus restored after press pick");

    // Pointer release must not double-pick.
    run_wide_frame(&ctx, pointer(target, false), |ui| draw(ui, &mut query, &mut picks));
    assert_eq!(picks, vec![1], "release must not double-pick");
    assert!(ctx.memory(|m| m.has_focus(id)), "editor focus retained after release");
}

#[test]
fn popup_list_keyboard_nav_enter_tab_armed_vs_unarmed() {
    let ctx = context();
    let t = Tokens::get();
    let options = sample_options(&t);
    let id = egui::Id::unique("popup_kbd_test");
    let popup_id = id.with("popup");
    let mut query = String::new();
    let mut last_pick = None;
    let mut last_enter = false;

    let draw = |ui: &mut Ui, query: &mut String, last_pick: &mut Option<usize>, last_enter: &mut bool| {
        let out = FilterSearchBar::new(id, "Search…").suggestions(SearchBarSuggestions::new(popup_id, &options)).show(ui, query);
        *last_pick = out.suggestion_picked;
        *last_enter = out.committed_enter;
    };

    run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query, &mut last_pick, &mut last_enter));
    ctx.memory_mut(|m| m.request_focus(id));
    for _ in 0..2 {
        run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query, &mut last_pick, &mut last_enter));
    }

    // Enter while unarmed passes through without accepting a suggestion.
    run_wide_frame(&ctx, key(egui::Key::Enter), |ui| draw(ui, &mut query, &mut last_pick, &mut last_enter));
    assert_eq!(last_pick, None, "unarmed Enter must not accept a suggestion");
    assert!(last_enter, "unarmed Enter must pass through as committed_enter");

    // Refocus and verify ArrowDown/ArrowUp wrap-around and armed Enter.
    ctx.memory_mut(|m| m.request_focus(id));
    for _ in 0..2 {
        run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query, &mut last_pick, &mut last_enter));
    }
    run_wide_frame(&ctx, key(egui::Key::ArrowDown), |ui| draw(ui, &mut query, &mut last_pick, &mut last_enter)); // arms 0
    run_wide_frame(&ctx, key(egui::Key::ArrowDown), |ui| draw(ui, &mut query, &mut last_pick, &mut last_enter)); // -> 1
    run_wide_frame(&ctx, key(egui::Key::ArrowUp), |ui| draw(ui, &mut query, &mut last_pick, &mut last_enter)); // -> 0
    run_wide_frame(&ctx, key(egui::Key::ArrowUp), |ui| draw(ui, &mut query, &mut last_pick, &mut last_enter)); // wraps -> 2
    run_wide_frame(&ctx, key(egui::Key::Enter), |ui| draw(ui, &mut query, &mut last_pick, &mut last_enter));
    assert_eq!(last_pick, Some(2), "wrapped ArrowUp + Enter accepts last row");
    assert!(!last_enter, "armed suggestion acceptance must consume Enter");

    // Tab acceptance when armed.
    for _ in 0..2 {
        run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query, &mut last_pick, &mut last_enter));
    }
    run_wide_frame(&ctx, key(egui::Key::ArrowDown), |ui| draw(ui, &mut query, &mut last_pick, &mut last_enter)); // arms 0
    run_wide_frame(&ctx, key(egui::Key::Tab), |ui| draw(ui, &mut query, &mut last_pick, &mut last_enter));
    assert_eq!(last_pick, Some(0), "armed Tab accepts highlighted row");
}

#[test]
fn popup_list_zero_count_and_empty_options_safe() {
    let ctx = context();
    let id = egui::Id::unique("popup_empty_test");
    let popup_id = id.with("popup");
    let mut query = String::new();
    let empty: [PopupOption<'_>; 0] = [];

    let draw = |ui: &mut Ui, query: &mut String| {
        FilterSearchBar::new(id, "Search…").suggestions(SearchBarSuggestions::new(popup_id, &empty)).show(ui, query);
    };

    run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query));
    ctx.memory_mut(|m| m.request_focus(id));
    run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query));
    assert!(!PopupList::is_open(&ctx), "empty options must never open popup");

    // Dismiss after commit stores count=0; ArrowDown/ArrowUp must never `% 0` or underflow.
    PopupList::dismiss_after_commit(&ctx, id, popup_id, "");
    run_wide_frame(&ctx, key(egui::Key::ArrowDown), |ui| draw(ui, &mut query));
    run_wide_frame(&ctx, key(egui::Key::ArrowDown), |ui| draw(ui, &mut query));
    run_wide_frame(&ctx, key(egui::Key::ArrowUp), |ui| draw(ui, &mut query));
    assert!(!PopupList::is_open(&ctx));
}

#[test]
fn popup_list_text_mutation_this_frame_guards_stale_enter() {
    let ctx = context();
    let t = Tokens::get();
    let options = sample_options(&t);
    let id = egui::Id::unique("popup_mutate_guard");
    let popup_id = id.with("popup");
    let mut query = String::new();
    let mut picked = None;

    let draw = |ui: &mut Ui, query: &mut String, picked: &mut Option<usize>| {
        let out = FilterSearchBar::new(id, "Search…").suggestions(SearchBarSuggestions::new(popup_id, &options)).show(ui, query);
        *picked = out.suggestion_picked;
    };

    run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query, &mut picked));
    ctx.memory_mut(|m| m.request_focus(id));
    for _ in 0..2 {
        run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query, &mut picked));
    }
    run_wide_frame(&ctx, key(egui::Key::ArrowDown), |ui| draw(ui, &mut query, &mut picked)); // arms row 0
    assert_eq!(picked, None);

    // Same frame carries both Text mutation and Enter: prepare_input must defer so stale row 0 is not accepted.
    let mut events = vec![egui::Event::Text("z".into())];
    events.extend(key(egui::Key::Enter));
    run_wide_frame(&ctx, events, |ui| draw(ui, &mut query, &mut picked));
    assert_eq!(picked, None, "same-frame Text + Enter must not commit stale suggestion");
    assert!(query.contains('z'));
}

#[test]
fn popup_list_escape_dismisses_popup_first_and_keeps_focus() {
    let ctx = context();
    let t = Tokens::get();
    let options = sample_options(&t);
    let id = egui::Id::unique("popup_esc_test");
    let popup_id = id.with("popup");
    let mut query = String::new();
    let mut esc_owned = false;
    let mut dialog_saw_esc = false;

    let draw = |ui: &mut Ui, query: &mut String, esc_owned: &mut bool, dialog_saw_esc: &mut bool| {
        *esc_owned = PopupList::dismiss_on_escape(ui.ctx());
        *dialog_saw_esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
        FilterSearchBar::new(id, "Search…").suggestions(SearchBarSuggestions::new(popup_id, &options)).show(ui, query);
    };

    run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query, &mut esc_owned, &mut dialog_saw_esc));
    ctx.memory_mut(|m| m.request_focus(id));
    for _ in 0..2 {
        run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query, &mut esc_owned, &mut dialog_saw_esc));
    }
    assert!(PopupList::is_open_for(&ctx, id));

    // First Escape dismisses popup only and keeps focus in editor.
    run_wide_frame(&ctx, key(egui::Key::Escape), |ui| draw(ui, &mut query, &mut esc_owned, &mut dialog_saw_esc));
    assert!(esc_owned, "open popup must own first Escape");
    assert!(!dialog_saw_esc, "Escape must be stripped before dialog cancel");
    assert!(!PopupList::is_open_for(&ctx, id), "popup must be closed after Escape");
    assert!(ctx.memory(|m| m.has_focus(id)), "editor must keep focus after popup Escape");

    // Second Escape (popup already closed) passes through to enclosing dialog.
    run_wide_frame(&ctx, key(egui::Key::Escape), |ui| draw(ui, &mut query, &mut esc_owned, &mut dialog_saw_esc));
    assert!(!esc_owned, "dismissed popup must not steal second Escape");
    assert!(dialog_saw_esc, "second Escape reaches enclosing dialog");
}

#[test]
fn popup_list_dismiss_after_commit_stays_closed_until_reopened() {
    let ctx = context();
    let t = Tokens::get();
    let options = sample_options(&t);
    let id = egui::Id::unique("popup_commit_dismiss");
    let popup_id = id.with("popup");
    let mut query = String::new();

    let draw = |ui: &mut Ui, query: &mut String| {
        FilterSearchBar::new(id, "Search…").suggestions(SearchBarSuggestions::new(popup_id, &options)).show(ui, query);
    };

    run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query));
    ctx.memory_mut(|m| m.request_focus(id));
    for _ in 0..2 {
        run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query));
    }
    assert!(PopupList::is_open_for(&ctx, id));

    // Dismiss after commit (verifies no nested lock under egui lock_nesting_report).
    PopupList::dismiss_after_commit(&ctx, id, popup_id, &query);
    run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query));
    assert!(!PopupList::is_open_for(&ctx, id), "popup stays closed while focused with unchanged text");

    // ArrowDown reopens cleanly.
    run_wide_frame(&ctx, key(egui::Key::ArrowDown), |ui| draw(ui, &mut query));
    assert!(PopupList::is_open_for(&ctx, id), "ArrowDown reopens dismissed popup");

    // clear_dismissed also reopens cleanly.
    PopupList::dismiss_after_commit(&ctx, id, popup_id, &query);
    run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query));
    assert!(!PopupList::is_open_for(&ctx, id));
    PopupList::clear_dismissed(&ctx, id);
    run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query));
    assert!(PopupList::is_open_for(&ctx, id), "clear_dismissed reopens popup");
}

#[test]
fn popup_list_scrollbar_chrome_drag_preserves_focus() {
    let ctx = context();
    let t = Tokens::get();
    let labels: Vec<String> = (1..=12).map(|i| format!("entry_{i:02}")).collect();
    let options: Vec<PopupOption<'_>> =
        labels.iter().map(|s| PopupOption { text: s.as_str(), detail: "Scrollable item", kind: "Item", color: t.form_ink }).collect();
    let id = egui::Id::unique("popup_scroll_chrome");
    let popup_id = id.with("popup");
    let mut query = String::new();
    let mut picked = None;

    let draw = |ui: &mut Ui, query: &mut String, picked: &mut Option<usize>| {
        let out = FilterSearchBar::new(id, "Search…").suggestions(SearchBarSuggestions::new(popup_id, &options)).show(ui, query);
        *picked = out.suggestion_picked;
    };

    run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query, &mut picked));
    ctx.memory_mut(|m| m.request_focus(id));
    for _ in 0..3 {
        run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query, &mut picked));
    }
    assert!(PopupList::is_open_for(&ctx, id));
    let area_rect = ctx.data(|d| d.get_temp::<Rect>(popup_id.with("area_rect"))).expect("per-popup area_rect stored");
    let rows = ctx.data(|d| d.get_temp::<Vec<Rect>>(popup_id.with("rows"))).unwrap();
    assert!(area_rect.is_positive());

    // Probe a point inside popup chrome (footer/frame margin) outside every suggestion row.
    let chrome_pos = pos2(area_rect.center().x, area_rect.bottom() - 4.0);
    assert!(area_rect.contains(chrome_pos) && !rows.iter().any(|r| r.contains(chrome_pos)));

    run_wide_frame(&ctx, pointer(chrome_pos, true), |ui| draw(ui, &mut query, &mut picked));
    assert_eq!(picked, None, "pressing popup chrome must not pick a row");
    assert!(ctx.memory(|m| m.has_focus(id)), "pressing popup chrome keeps editor focused");
    assert!(PopupList::is_open_for(&ctx, id), "popup stays open while holding chrome");

    run_wide_frame(&ctx, vec![egui::Event::PointerMoved(chrome_pos + vec2(0.0, 2.0))], |ui| draw(ui, &mut query, &mut picked));
    assert!(ctx.memory(|m| m.has_focus(id)));
    assert!(PopupList::is_open_for(&ctx, id));

    run_wide_frame(&ctx, pointer(chrome_pos + vec2(0.0, 2.0), false), |ui| draw(ui, &mut query, &mut picked));
    assert!(ctx.memory(|m| m.has_focus(id)), "releasing popup chrome preserves editor focus");
    assert!(PopupList::is_open_for(&ctx, id), "popup stays open after chrome drag release");
}

#[test]
fn two_filter_search_bars_have_independent_popup_state() {
    let ctx = context();
    let t = Tokens::get();
    let options = sample_options(&t);
    let id_a = egui::Id::unique("bar_a");
    let id_b = egui::Id::unique("bar_b");
    let popup_a = id_a.with("popup");
    let popup_b = id_b.with("popup");
    let mut query_a = String::new();
    let mut query_b = String::new();

    let draw = |ui: &mut Ui, query_a: &mut String, query_b: &mut String| {
        FilterSearchBar::new(id_a, "Search A…").suggestions(SearchBarSuggestions::new(popup_a, &options)).show(ui, query_a);
        ui.add_space(8.0);
        FilterSearchBar::new(id_b, "Search B…").suggestions(SearchBarSuggestions::new(popup_b, &options)).show(ui, query_b);
    };

    run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query_a, &mut query_b));
    ctx.memory_mut(|m| m.request_focus(id_a));
    for _ in 0..2 {
        run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query_a, &mut query_b));
    }
    assert!(PopupList::is_open_for(&ctx, id_a));
    assert!(!PopupList::is_open_for(&ctx, id_b));

    // Dismissing bar A must not interfere with bar B.
    PopupList::dismiss_after_commit(&ctx, id_a, popup_a, &query_a);
    ctx.memory_mut(|m| m.request_focus(id_b));
    for _ in 0..2 {
        run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query_a, &mut query_b));
    }
    assert!(!PopupList::is_open_for(&ctx, id_a));
    assert!(PopupList::is_open_for(&ctx, id_b));
    assert!(ctx.data(|d| d.get_temp::<Rect>(popup_b.with("area_rect"))).is_some());
}

#[test]
fn filter_chip_strip_empty_zero_height_remove_toggle_clear_wrap_and_action_chip() {
    let ctx = context();

    // 1. Empty strip allocates strictly 0 pt height.
    run_wide_frame(&ctx, vec![], |ui| {
        let before_y = ui.cursor().min.y;
        let out = FilterChipStrip::new(&[]).show(ui);
        let after_y = ui.cursor().min.y;
        assert!(!out.visible);
        assert_eq!(after_y, before_y, "empty chip strip must allocate 0 pt height");
    });

    // 2. Non-empty strip: remove index, toggle, clear-all.
    let mut removed = None;
    let mut toggled = false;
    let mut cleared_all = false;
    let draw = |ui: &mut Ui, removed: &mut Option<usize>, toggled: &mut bool, cleared_all: &mut bool| {
        let chips = [
            FilterChipItem::new("Category: Audio").target("chip:0"),
            FilterChipItem::new("Tag: verified").target("chip:1"),
            FilterChipItem::new("Owner: core").target("chip:2"),
        ];
        let out = FilterChipStrip::new(&chips)
            .toggle(FilterStripToggle::new("Match all", true).target("chip:toggle"))
            .clear_all("Clear all")
            .clear_all_target("chip:clear")
            .show(ui);
        if out.removed.is_some() {
            *removed = out.removed;
        }
        *toggled |= out.toggled;
        *cleared_all |= out.cleared_all;
    };
    run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut removed, &mut toggled, &mut cleared_all));

    let chip1 = registry::rect_of("chip:1").unwrap().center();
    run_wide_frame(&ctx, pointer(chip1, true), |ui| draw(ui, &mut removed, &mut toggled, &mut cleared_all));
    run_wide_frame(&ctx, pointer(chip1, false), |ui| draw(ui, &mut removed, &mut toggled, &mut cleared_all));
    assert_eq!(removed, Some(1));

    let toggle_pos = registry::rect_of("chip:toggle").unwrap().center();
    run_wide_frame(&ctx, pointer(toggle_pos, true), |ui| draw(ui, &mut removed, &mut toggled, &mut cleared_all));
    run_wide_frame(&ctx, pointer(toggle_pos, false), |ui| draw(ui, &mut removed, &mut toggled, &mut cleared_all));
    assert!(toggled);

    let clear_pos = registry::rect_of("chip:clear").unwrap().center();
    run_wide_frame(&ctx, pointer(clear_pos, true), |ui| draw(ui, &mut removed, &mut toggled, &mut cleared_all));
    run_wide_frame(&ctx, pointer(clear_pos, false), |ui| draw(ui, &mut removed, &mut toggled, &mut cleared_all));
    assert!(cleared_all);

    // 3. Narrow width wrapping.
    run_wide_frame(&ctx, vec![], |ui| {
        ui.allocate_ui(vec2(170.0, 0.0), |ui| {
            let chips = [
                FilterChipItem::new("Category: Audio").target("wrap:0"),
                FilterChipItem::new("Tag: verified").target("wrap:1"),
                FilterChipItem::new("Owner: core-platform").target("wrap:2"),
            ];
            FilterChipStrip::new(&chips).show(ui);
        });
    });
    let first = registry::rect_of("wrap:0").unwrap();
    let last = registry::rect_of("wrap:2").unwrap();
    assert!(last.top() > first.top(), "chip strip must wrap onto multiple rows in narrow container");

    // 4. Chip::action middle-elides, never renders a close cross, and honours square themes.
    let square = Tokens { radius_xl: 0, control_radius: 0, ..Tokens::light() };
    let _guard = solidcraft_theme::scoped_tokens(square);
    let output = run_wide_frame(&ctx, vec![], |ui| {
        Chip::action("Workspace/Services/Telemetry/PrimaryNode").middle_elide(true).max_width(110.0).selected(true).show(ui);
        let _ = nav_chip(ui, "Overview", false);
        let _ = removable_chip(ui, "Tag: alpha", false);
    });
    let mut saw_elided = false;
    let mut saw_square = false;
    for clipped in &output.shapes {
        each_shape(&clipped.shape, &mut |shape| match shape {
            egui::Shape::Text(text) if text.galley.text().contains('…') => saw_elided = true,
            egui::Shape::Rect(rect) if rect.fill == square.selected_bg && rect.corner_radius == egui::CornerRadius::ZERO => saw_square = true,
            _ => {}
        });
    }
    assert!(saw_elided, "middle_elide chip must produce middle ellipsis when width-bounded");
    assert!(saw_square, "square theme (radius_xl == 0) must keep zero corner radius on chips");
}

#[test]
fn disabled_filter_search_bar_is_inert_and_hides_clear() {
    let ctx = context();
    let id = egui::Id::unique("disabled_search_test");
    let items = sample_scope_items();
    let mut query = "locked".to_owned();
    let mut clear_shown = true;

    let draw = |ui: &mut Ui, query: &mut String, clear_shown: &mut bool| {
        ui.add_enabled_ui(false, |ui| {
            let out = FilterSearchBar::new(id, "Search…").scope(SearchBarScope::new("All", &items)).show(ui, query);
            *clear_shown = out.layout.clear_rect.is_some();
        });
    };

    run_wide_frame(&ctx, vec![], |ui| draw(ui, &mut query, &mut clear_shown));
    assert!(!clear_shown, "disabled search bar hides clear button");
    run_wide_frame(&ctx, vec![egui::Event::Text("abc".into())], |ui| draw(ui, &mut query, &mut clear_shown));
    assert_eq!(query, "locked", "disabled search bar ignores input");
}
