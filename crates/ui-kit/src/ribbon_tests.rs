//! The ribbon from plain data, no app: how groups fit, and what a click on the tab row or the
//! panel row returns.
use super::*;

fn sizes(buttons: &[usize]) -> Vec<PanelSize> {
    buttons
        .iter()
        .map(|&b| PanelSize { buttons: vec![ButtonSize { width: BUTTON_MIN_WIDTH, min_width: BUTTON_MIN_WIDTH }; b], gallery: false })
        .collect()
}

fn used_with_more(plans: &[Plan]) -> f32 {
    used(plans) + if plans.iter().any(|p| p.fit == Fit::More) { MORE_ROOM } else { 0.0 }
}

#[test]
fn panels_give_up_one_button_at_a_time_then_move_to_more_and_none_is_dropped() {
    // A panel with 14 buttons and three default ones.
    let panels = sizes(&[14, 4, 2, 2]);
    let full: f32 = [14, 4, 2, 2].iter().map(|&b| panel_width(&vec![BUTTON_MIN_WIDTH; b]) + PANEL_GAP).sum();
    let all = |plans: &[Plan]| plans.iter().map(|p| (p.fit, p.shown)).collect::<Vec<_>>();
    assert_eq!(all(&fit(&panels, full)), [(Fit::Buttons, 14), (Fit::Buttons, 4), (Fit::Buttons, 2), (Fit::Buttons, 2)]);
    // A little short: the widest panel hands one button to its drop-down; the others keep all theirs.
    assert_eq!(all(&fit(&panels, full - 10.0)), [(Fit::Buttons, 13), (Fit::Buttons, 4), (Fit::Buttons, 2), (Fit::Buttons, 2)]);
    // Every panel down to one button (collapsed) fits.
    let collapsed = 4.0 * (COLLAPSED_WIDTH + PANEL_GAP);
    assert_eq!(all(&fit(&panels, collapsed)), [(Fit::Collapsed, 1); 4]);
    // Narrower: the last one goes into the » menu, and the room it frees goes back to buttons.
    let more = fit(&panels, collapsed - 1.0);
    assert_eq!(more.iter().map(|p| p.fit).collect::<Vec<_>>(), [Fit::Collapsed, Fit::Collapsed, Fit::Collapsed, Fit::More]);
    assert!(more.iter().take(3).all(|p| p.shown >= 1));
    let more = fit(&sizes(&[14, 4, 2, 2, 2, 2]), 5.0 * (COLLAPSED_WIDTH + PANEL_GAP) + MORE_ROOM - 1.0);
    assert_eq!(more.last().unwrap().fit, Fit::More);
    assert!(more.iter().any(|p| p.fit == Fit::Buttons && p.shown > 1), "overflow room restores buttons");
    // Then all of them.
    assert!(fit(&panels, 0.0).iter().all(|p| p.fit == Fit::More));
    assert_eq!(fit(&panels, f32::NAN).len(), 4);
    // No cap: every additional button keeps its width and gap.
    assert_eq!(panel_width(&[BUTTON_MIN_WIDTH; 30]) - panel_width(&[BUTTON_MIN_WIDTH; 20]), 10.0 * (BUTTON_MIN_WIDTH + BUTTON_GAP));
}

/// #2108: whatever the room, the toolbar uses it. It never leaves more than one button's width
/// blank while something is hidden, never runs past the room, and shrinks steadily as the
/// room does (so a few pixels never flip it back and forth).
#[test]
fn panels_fill_the_room_they_have_at_every_width() {
    let layouts = [
        // SOLID: CREATE, MODIFY, ASSEMBLE, CONFIGURE, CONSTRUCT, INSPECT, INSERT, SELECT.
        vec![(4, false), (4, false), (3, false), (2, false), (2, false), (2, false), (2, false), (0, false)],
        // SKETCH: labelled CREATE, then MODIFY … FINISH SKETCH.
        vec![(8, true), (2, false), (3, false), (6, false), (2, false), (2, false), (0, false), (1, false)],
        // Many pins on one panel.
        vec![(14, false), (4, false), (2, false), (2, false)],
    ];
    for layout in layouts {
        let panels: Vec<PanelSize> = layout
            .iter()
            .map(|&(buttons, labelled)| PanelSize {
                buttons: (0..buttons)
                    .map(|i| ButtonSize {
                        width: if labelled { BUTTON_MAX_WIDTH - (i % 3) as f32 * 5.0 } else { BUTTON_MIN_WIDTH },
                        min_width: BUTTON_MIN_WIDTH,
                    })
                    .collect(),
                gallery: false,
            })
            .collect();
        let mut last: Option<(f32, usize)> = None;
        for room in (0..=2000).rev().map(|r| r as f32) {
            let plans = fit(&panels, room);
            let width = used_with_more(&plans);
            let hidden = plans
                .iter()
                .zip(&panels)
                .any(|(p, s)| p.fit != Fit::Buttons || p.shown < s.buttons.len() || p.widths.iter().zip(&s.buttons).any(|(w, b)| *w < b.width));
            let more = plans.iter().filter(|p| p.fit == Fit::More).count();
            if more < panels.len() {
                assert!(width <= room + 0.01, "{layout:?} at {room}: {width} overruns");
            }
            // One button: an icon's stride, or a collapsed panel's when the next panel waits in the » menu.
            let button = if more > 0 { COLLAPSED_WIDTH + PANEL_GAP } else { BUTTON_MIN_WIDTH + BUTTON_GAP };
            if hidden && more < panels.len() {
                assert!(room - width < button, "{layout:?} at {room}: {} px blank while something is hidden", room - width);
            }
            // Fewer pixels never bring a panel back out of the » menu.
            if let Some((_, prev_more)) = last {
                assert!(more >= prev_more, "{layout:?} at {room}: a panel came back out of the » menu");
            }
            last = Some((width, more));
            // A panel shows its icons: one at the very least.
            for (p, s) in plans.iter().zip(&panels) {
                if p.fit != Fit::More && !s.buttons.is_empty() {
                    assert!(p.shown >= 1, "{layout:?} at {room}: a panel without icons");
                }
            }
        }
    }
}

#[test]
fn variable_width_buttons_narrow_before_rightmost_equal_panels_lose_buttons() {
    let panels = vec![PanelSize {
        buttons: vec![
            ButtonSize { width: 76.0, min_width: BUTTON_MIN_WIDTH },
            ButtonSize { width: 63.0, min_width: BUTTON_MIN_WIDTH },
            ButtonSize { width: 54.0, min_width: BUTTON_MIN_WIDTH },
        ],
        gallery: false,
    }];
    let full = used(&panels.iter().map(Plan::full).collect::<Vec<_>>());
    let narrow = fit(&panels, full - 1.0);
    assert_eq!(narrow[0].shown, 3);
    assert_eq!(narrow[0].widths, [75.0, 62.0, 54.0]);
    let minimum = panel_width(&[BUTTON_MIN_WIDTH; 3]) + PANEL_GAP;
    let narrow = fit(&panels, minimum);
    assert_eq!(narrow[0].shown, 3);
    assert_eq!(narrow[0].widths, [BUTTON_MIN_WIDTH; 3]);
    assert_eq!(fit(&panels, minimum - 1.0)[0].shown, 2);

    let equal = sizes(&[3, 3]);
    let full = used(&equal.iter().map(Plan::full).collect::<Vec<_>>());
    assert_eq!(fit(&equal, full - 1.0).iter().map(|p| p.shown).collect::<Vec<_>>(), [3, 2]);
}

#[test]
fn constraint_gallery_stays_fixed_and_hands_all_cells_to_the_menu_together() {
    let panels = vec![PanelSize {
        buttons: vec![
            ButtonSize { width: BUTTON_MAX_WIDTH, min_width: BUTTON_MIN_WIDTH },
            ButtonSize { width: GALLERY_WIDTH, min_width: GALLERY_WIDTH },
        ],
        gallery: false,
    }];
    let minimum = panel_width(&[BUTTON_MIN_WIDTH, GALLERY_WIDTH]) + PANEL_GAP;
    let narrow = fit(&panels, minimum);
    assert_eq!(narrow[0].shown, 2);
    assert_eq!(narrow[0].widths, [BUTTON_MIN_WIDTH, GALLERY_WIDTH]);
    let collapsed = fit(&panels, minimum - 1.0);
    assert_eq!((collapsed[0].fit, collapsed[0].shown), (Fit::Collapsed, 1));
}

/// The standard ribbon's constraint gallery is the panel's last button, as before #6165: it goes
/// to the drop-down before any large button does.
#[test]
fn standard_gallery_goes_before_the_large_buttons() {
    let large = ButtonSize { width: BUTTON_MIN_WIDTH, min_width: BUTTON_MIN_WIDTH };
    let gallery = ButtonSize { width: GALLERY_WIDTH, min_width: GALLERY_WIDTH };
    let panels = vec![PanelSize { buttons: vec![large, large, large, gallery], gallery: false }];
    let full = used(&panels.iter().map(Plan::full).collect::<Vec<_>>());
    let short = fit(&panels, full - 1.0);
    assert_eq!((short[0].shown, short[0].gallery_shown()), (3, false));
    assert_eq!(short[0].visible(), [BUTTON_MIN_WIDTH; 3]);
}

/// #6165: a panel keeps its gallery and one large button while its other large buttons go to
/// the drop-down, and every large button that can go goes before any gallery does.
#[test]
fn galleries_stay_while_large_buttons_go_to_the_drop_down() {
    let large = ButtonSize { width: BUTTON_MIN_WIDTH, min_width: BUTTON_MIN_WIDTH };
    let width = gallery_width(12, true, true, IconScale::default());
    assert_eq!(width, 102.0);
    assert_eq!(gallery_width(6, true, false, IconScale::default()), GALLERY_WIDTH);
    let gallery = ButtonSize { width, min_width: width };
    let panels =
        vec![PanelSize { buttons: vec![large, large, large, gallery], gallery: true }, PanelSize { buttons: vec![large, large], gallery: false }];
    let full = used(&panels.iter().map(Plan::full).collect::<Vec<_>>());
    // A little short: the gallery panel's last large button goes, its gallery stays.
    let short = fit(&panels, full - 1.0);
    assert_eq!((short[0].shown, short[0].gallery_shown()), (3, true));
    assert_eq!(short[0].visible(), [BUTTON_MIN_WIDTH, BUTTON_MIN_WIDTH, width]);
    // Shorter: every large button that can go goes before any gallery does.
    let room = panel_width(&[BUTTON_MIN_WIDTH, width]) + COLLAPSED_WIDTH + 2.0 * PANEL_GAP;
    let tight = fit(&panels, room);
    assert_eq!((tight[0].shown, tight[0].gallery_shown()), (2, true));
    assert_eq!(tight[1].fit, Fit::Collapsed);
    // Shorter still: the last large button goes, and the gallery stays on its own.
    let alone = fit(&panels, room - 1.0);
    assert_eq!((alone[0].fit, alone[0].shown, alone[0].gallery_shown()), (Fit::Buttons, 1, true));
    assert_eq!(alone[0].visible(), [width]);
    // Narrower than the gallery: the panel collapses.
    let room = panel_width(&[width]) + COLLAPSED_WIDTH + 2.0 * PANEL_GAP;
    assert_eq!(fit(&panels, room)[0].fit, Fit::Buttons);
    assert_eq!(fit(&panels, room - 1.0)[0].fit, Fit::Collapsed);
}

/// The small-icon ribbon fills its galleries column by column, three rows under labels.
#[test]
fn small_icon_galleries_fill_column_by_column() {
    let at = pos2(0.0, 0.0);
    let cell = |i| gallery_cell(at, i, true, true, IconScale::default()).min;
    assert_eq!([cell(0), cell(1), cell(2), cell(3)], [pos2(0.0, 3.0), pos2(0.0, 24.0), pos2(0.0, 45.0), pos2(26.0, 3.0)]);
    // The standard gallery keeps its rows: the default six 3 x 2, read row by row.
    assert_eq!(gallery_cell(at, 3, true, false, IconScale::default()).min, pos2(0.0, 29.0));
    assert!(section_height(true) < section_height(false));
}

const HANDLES: Handles<'static> = Handles {
    button: &["t:button:"],
    button_rect: "t:rect:",
    split: "t:split:",
    cell: &["t:cell:"],
    collapsed: "t:collapsed:",
    section: "t:section:",
    section_target: "t:section_target:",
    group: "t:group:",
    running: "t:running:",
    reveal: "t:reveal",
    more: "t:more",
    more_row: "t:more_row:",
    collapsed_count: "t:collapsed",
    more_count: "t:in_more",
    trimmed_count: "t:trimmed",
    drag: "t:drag",
    drag_remove: "t:drag_remove",
};

fn button(id: &'static str, enabled: bool) -> Button<'static> {
    Button {
        id,
        run: id,
        label: id,
        name: id,
        icon: "box",
        size: ButtonSize { width: BUTTON_MAX_WIDTH, min_width: BUTTON_MIN_WIDTH },
        planned: false,
        enabled,
        pressed: false,
        exit: false,
        split: None,
        app_paints: false,
        covers: &[],
    }
}

fn group(key: &'static str, buttons: Vec<Button<'static>>) -> Group<'static> {
    let more = buttons.iter().map(|b| crate::Item::action(b.id, b.label, b.icon).on_if(b.enabled)).collect();
    let commands = buttons.iter().map(|b| b.id).collect();
    Group {
        key,
        name: key,
        label: key,
        tip: key,
        buttons,
        cells: Vec::new(),
        commands,
        icon: Some("box"),
        enabled: true,
        open: false,
        running: None,
        more,
    }
}

/// Two groups, the second with a disabled button, in a row `width` wide.
struct RowRig {
    ctx: egui::Context,
    width: f32,
    time: std::cell::Cell<f64>,
    /// Each text the last frame painted, at its centre.
    texts: std::cell::RefCell<Vec<(String, egui::Pos2)>>,
    /// The commands dragged off the row.
    removed: std::cell::RefCell<Vec<String>>,
    menu_definitions: std::cell::Cell<usize>,
}

impl RowRig {
    fn new(width: f32) -> RowRig {
        let rig = RowRig {
            ctx: crate::test_support::context(),
            width,
            time: std::cell::Cell::new(0.0),
            texts: Default::default(),
            removed: Default::default(),
            menu_definitions: Default::default(),
        };
        rig.frame(Vec::new());
        rig
    }

    fn frame(&self, events: Vec<egui::Event>) -> Vec<Action> {
        solidcraft_ui_registry::clear_handles();
        self.time.set(self.time.get() + 1.0 / 60.0);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 400.0))),
            time: Some(self.time.get()),
            events,
            focused: true,
            ..Default::default()
        };
        let t = Tokens::get();
        let row = Row {
            groups: vec![
                group("A", vec![button("a.one", true), button("a.two", true)]),
                group("B", vec![button("b.on", true), button("b.off", false)]),
            ],
            labels: true,
            small_icons: false,
            icon_scale: Default::default(),
            accent: solidcraft_theme::TabAccent::for_ramp(&t, solidcraft_theme::AccentRamp::Main),
            exit: false,
            reveal: None,
            more_tip: "More",
            handles: HANDLES,
        };
        let mut actions = Vec::new();
        let output = crate::test_support::raw_frame(&self.ctx, input, |ui| {
            let rect = Rect::from_min_size(pos2(0.0, 30.0), vec2(self.width, GROUP_HEIGHT + 1.0));
            actions = show(ui, &row, rect, &mut |_| {
                self.menu_definitions.set(self.menu_definitions.get() + 1);
                None
            })
            .actions;
            let dropped = actions.iter().any(|a| matches!(a, Action::Drop { .. }));
            self.removed.borrow_mut().extend(drag_end(ui, rect, None, dropped, &|_| Some("box".to_string()), &HANDLES));
        });
        *self.texts.borrow_mut() =
            crate::test_support::text_shapes(&output).map(|s| (s.galley.text().to_string(), s.visual_bounding_rect().center())).collect();
        actions
    }

    fn click(&self, at: egui::Pos2) -> Vec<Action> {
        self.time.set(self.time.get() + 1.0);
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let mut actions = self.frame(vec![egui::Event::PointerMoved(at)]);
        actions.extend(self.frame(vec![egui::Event::PointerMoved(at), press(true)]));
        actions.extend(self.frame(vec![egui::Event::PointerMoved(at), press(false)]));
        actions
    }

    /// Where the last frame painted `text`.
    fn text(&self, text: &str) -> egui::Pos2 {
        self.texts.borrow().iter().find(|(t, _)| t == text).map(|(_, at)| *at).unwrap_or_else(|| panic!("{text} is painted"))
    }

    fn at(&self, name: &str) -> egui::Pos2 {
        solidcraft_ui_registry::handle_at(name)
            .or_else(|| solidcraft_ui_registry::rect_of(name).map(|r| r.center()))
            .unwrap_or_else(|| panic!("{name} is drawn"))
    }
}

/// Building a folded group's full command tree is deferred until its menu is needed.
#[test]
fn closed_ribbon_overflow_does_not_build_command_menus() {
    let rig = RowRig::new(60.0);
    for _ in 0..3 {
        rig.frame(Vec::new());
    }
    assert!(solidcraft_ui_registry::count_of("t:in_more").is_some_and(|count| count > 0.0));
    assert_eq!(rig.menu_definitions.get(), 0, "closed overflow must not query command definitions");
    rig.click(rig.at("t:more"));
    rig.frame(Vec::new());
    assert!(rig.menu_definitions.get() > 0, "opening overflow builds its shared menu tree");
    rig.click(pos2(900.0, 300.0));
    rig.frame(Vec::new());
    let closed = rig.menu_definitions.get();
    rig.frame(Vec::new());
    assert_eq!(rig.menu_definitions.get(), closed, "closed menu stops rebuilding definitions");
}

/// A click on a button returns its command, with the button's rect; a disabled one returns
/// nothing; a click on a group's label asks for its menu.
#[test]
fn a_click_on_a_button_returns_its_command_and_a_disabled_one_nothing() {
    let rig = RowRig::new(800.0);
    let actions = rig.click(rig.at("t:button:a.two"));
    let [Action::Run { id, rect, place }] = actions.as_slice() else { panic!("{actions:?}") };
    assert_eq!((id.as_str(), *place), ("a.two", Place::Button));
    assert_eq!(Some(*rect), solidcraft_ui_registry::rect_of("t:rect:a.two"));
    assert_eq!(rig.click(rig.at("t:button:b.off")), Vec::new(), "a disabled button runs nothing");
    assert_eq!(rig.click(rig.at("t:section:B")), vec![Action::Section { group: 1 }]);
    assert_eq!(solidcraft_ui_registry::count_of("t:in_more"), Some(0.0));
}

/// Too narrow for both groups: the last goes into the » menu, whose rows run their commands, and
/// a disabled row runs nothing there either.
#[test]
fn a_group_that_does_not_fit_is_in_the_more_menu() {
    let rig = RowRig::new(COLLAPSED_WIDTH + MORE_ROOM + 8.0);
    assert_eq!(solidcraft_ui_registry::count_of("t:in_more"), Some(1.0));
    assert_eq!(solidcraft_ui_registry::count_of("t:collapsed"), Some(1.0));
    assert!(solidcraft_ui_registry::handle_at("t:button:b.on").is_none(), "B is not on the row");
    assert_eq!(rig.click(rig.at("t:collapsed:A")), vec![Action::Open { group: 0 }]);
    let open_b = || {
        assert_eq!(rig.click(rig.at("t:more")), Vec::new(), "» opens its menu");
        rig.frame(Vec::new());
        let b = rig.text("B");
        for _ in 0..3 {
            rig.frame(vec![egui::Event::PointerMoved(b)]);
        }
    };
    open_b();
    let picked_rect = solidcraft_ui_registry::rect_of("t:more_row:b.on").unwrap();
    let actions = rig.click(rig.at("t:more_row:b.on"));
    let [Action::Run { id, rect, place }] = actions.as_slice() else { panic!("{actions:?}") };
    assert_eq!((id.as_str(), *place), ("b.on", Place::More));
    assert_eq!(*rect, picked_rect, "overflow actions anchor to the selected row");
    open_b();
    assert_eq!(rig.click(rig.at("t:more_row:b.off")), Vec::new(), "a disabled row runs nothing");
}

const TAB_HANDLES: TabHandles<'static> = TabHandles { tab: "t:tab:", tab_rect: "t:tab_rect:", add: "t:add", action: "t:action:" };

/// A tab row with three tabs (the last contextual, under an alias), the + button and two buttons
/// after the search field, one of them not ready.
struct TabsRig {
    ctx: egui::Context,
    time: std::cell::Cell<f64>,
    width: f32,
}

impl TabsRig {
    fn new() -> TabsRig {
        TabsRig::with_width(900.0)
    }

    fn with_width(width: f32) -> TabsRig {
        let rig = TabsRig { ctx: crate::test_support::context(), time: std::cell::Cell::new(0.0), width };
        rig.frame(Vec::new());
        rig
    }

    fn frame(&self, events: Vec<egui::Event>) -> Vec<TabAction> {
        solidcraft_ui_registry::clear_handles();
        self.time.set(self.time.get() + 1.0 / 60.0);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 400.0))),
            time: Some(self.time.get()),
            events,
            focused: true,
            ..Default::default()
        };
        let t = Tokens::get();
        let accent = solidcraft_theme::TabAccent::for_ramp(&t, solidcraft_theme::AccentRamp::Main);
        let row = Tabs {
            tabs: vec![
                Tab { id: "ONE", label: "One", accent, contextual: false, aliases: &[] },
                Tab { id: "TWO", label: "Two", accent, contextual: false, aliases: &[] },
                Tab { id: "EDIT", label: "Edit", accent, contextual: true, aliases: &["OLD"] },
            ],
            active: "ONE",
            add: Some("Tabs"),
            menu_open_from: &|_| false,
            search_width: 120.0,
            fold_search: false,
            buttons: vec![TabButton { id: "go", label: "Go", ready: Ok(()) }, TabButton { id: "stop", label: "Stop", ready: Err("Nothing runs") }],
            floating: false,
            underline: None,
            handles: TAB_HANDLES,
        };
        let mut actions = Vec::new();
        crate::test_support::raw_frame(&self.ctx, input, |ui| {
            actions = tabs(ui, &row, Rect::from_min_size(egui::Pos2::ZERO, vec2(self.width, TAB_ROW_HEIGHT))).actions;
        });
        actions
    }

    fn press(&self, at: egui::Pos2, button: egui::PointerButton) -> Vec<TabAction> {
        self.time.set(self.time.get() + 1.0);
        let event = |pressed| egui::Event::PointerButton { pos: at, button, pressed, modifiers: egui::Modifiers::NONE };
        let mut actions = self.frame(vec![egui::Event::PointerMoved(at)]);
        actions.extend(self.frame(vec![egui::Event::PointerMoved(at), event(true)]));
        actions.extend(self.frame(vec![egui::Event::PointerMoved(at), event(false)]));
        actions
    }

    fn click(&self, name: &str) -> Vec<TabAction> {
        let at = solidcraft_ui_registry::rect_of(name).map(|r| r.center()).or_else(|| solidcraft_ui_registry::handle_at(name));
        self.press(at.unwrap_or_else(|| panic!("{name} is drawn")), egui::PointerButton::Primary)
    }
}

/// A click on a tab selects it (saying whether it was the selected one), a right-click asks for
/// the menu, the + button for its menu at its rect, and a button that is ready runs while one
/// that is not runs nothing; an alias is published at its tab.
#[test]
fn the_tab_row_returns_what_was_clicked() {
    let rig = TabsRig::new();
    assert_eq!(rig.click("t:tab_rect:TWO"), vec![TabAction::Select { index: 1, already: false }]);
    assert_eq!(rig.click("t:tab_rect:ONE"), vec![TabAction::Select { index: 0, already: true }]);
    let edit = solidcraft_ui_registry::rect_of("t:tab_rect:EDIT").expect("the contextual tab is drawn");
    assert_eq!(solidcraft_ui_registry::handle_at("t:tab:OLD"), Some(edit.center()), "its alias is published at it");
    let actions = rig.press(edit.center(), egui::PointerButton::Secondary);
    assert!(matches!(actions.as_slice(), [TabAction::Menu { .. }]), "{actions:?}");
    let add = solidcraft_ui_registry::rect_of("t:add").expect("the + button is drawn");
    assert_eq!(rig.click("t:add"), vec![TabAction::Add { rect: add }]);
    assert_eq!(rig.click("t:action:go"), vec![TabAction::Run { id: "go".into() }]);
    assert_eq!(rig.click("t:action:stop"), Vec::new(), "a button that is not ready runs nothing");
}

/// #17417: when the tabs do not fit the row, a plain mouse wheel over them scrolls them sideways,
/// as it does the History bar's strip.
#[test]
fn the_mouse_wheel_scrolls_tabs_that_do_not_fit_the_row() {
    // Only the first tab fits the room the row leaves beside the search field and the buttons.
    let rig = TabsRig::with_width(300.0);
    let over = solidcraft_ui_registry::rect_of("t:tab_rect:ONE").expect("the first tab is drawn").center();
    assert!(solidcraft_ui_registry::rect_of("t:tab_rect:EDIT").is_none(), "the last tab is out of view");
    for _ in 0..10 {
        let wheel = egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, -60.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        };
        rig.frame(vec![egui::Event::PointerMoved(over), wheel]);
    }
    for _ in 0..30 {
        rig.frame(Vec::new());
    }
    assert!(solidcraft_ui_registry::rect_of("t:tab_rect:EDIT").is_some(), "the wheel brought the last tab into view");
}

// Menus use the shared Item renderer; its keyboard, disabled, secondary-action and drag
// contracts are exercised by menu_popup tests. Ribbon geometry and drops stay covered here.
impl RowRig {
    /// Press at `from`, move past the drag threshold, then to `to`, and release there.
    fn drag(&self, from: egui::Pos2, to: egui::Pos2) -> Vec<Action> {
        let button =
            |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let mut actions = self.frame(vec![egui::Event::PointerMoved(from)]);
        actions.extend(self.frame(vec![button(from, true)]));
        actions.extend(self.frame(vec![egui::Event::PointerMoved(from + vec2(0.0, 10.0))]));
        actions.extend(self.frame(vec![egui::Event::PointerMoved(to)]));
        actions.extend(self.frame(vec![egui::Event::PointerMoved(to)]));
        actions.extend(self.frame(vec![button(to, false)]));
        actions
    }
}

/// A button dragged onto another goes before it, onto a group's label to its end; dragged off
/// the row and released it is removed, its ghost crossed out while it would be.
#[test]
fn buttons_are_dropped_before_a_button_at_a_groups_end_or_removed_off_the_row() {
    let rig = RowRig::new(800.0);
    let drops = |actions: Vec<Action>| actions.into_iter().filter(|a| matches!(a, Action::Drop { .. })).collect::<Vec<_>>();
    let actions = rig.drag(rig.at("t:button:a.one"), rig.at("t:button:a.two"));
    assert_eq!(drops(actions), vec![Action::Drop { id: "a.one".into(), group: 0, before: Some("a.two".into()) }]);
    let actions = rig.drag(rig.at("t:button:a.two"), rig.at("t:section:B"));
    assert_eq!(drops(actions), vec![Action::Drop { id: "a.two".into(), group: 1, before: None }]);
    assert!(rig.removed.borrow().is_empty(), "nothing left the row");
    let from = rig.at("t:button:b.on");
    let mut actions = rig.frame(vec![egui::Event::PointerMoved(from)]);
    let press = |pressed| egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    actions.extend(rig.frame(vec![press(true)]));
    actions.extend(rig.frame(vec![egui::Event::PointerMoved(from + vec2(0.0, 10.0))]));
    let away = pos2(500.0, 300.0);
    actions.extend(rig.frame(vec![egui::Event::PointerMoved(away)]));
    assert!(solidcraft_ui_registry::handle_at("t:drag_remove").is_some(), "the ghost shows it would be removed");
    actions.extend(rig.frame(vec![egui::Event::PointerButton {
        pos: away,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    }]));
    assert_eq!(drops(actions), Vec::new());
    assert_eq!(*rig.removed.borrow(), ["b.on"]);
}

#[test]
fn button_icons_fill_the_room_around_them_without_reaching_the_label() {
    // The icons are drawn in the room around them (#22061), larger than the 26 and 30 points they
    // were, and the exit button takes the same room as the rest.
    assert!(button_icon_side(true) > 26.0, "a labelled button's icon is larger than it was");
    assert!(button_icon_side(false) > 30.0, "an icon-only button's icon is larger than it was");
    // Above a label the icon, centred 16 points down, ends before the label starts where it is
    // painted, a two-line label too (raised to fit the button); in an icon-only button it fits
    // the button's height.
    let ctx = crate::test_support::context();
    let mut heights = Vec::new();
    crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
        for label in ["Hole", "Extrude Cut"] {
            let galley = button_galley(ui.painter(), label, 30.0, Color32::WHITE);
            heights.push((galley.rows.len(), galley.size().y));
        }
    });
    assert_eq!(heights.iter().map(|(rows, _)| *rows).collect::<Vec<_>>(), [1, 2], "one label of each: {heights:?}");
    let whole = Rect::from_min_size(Pos2::ZERO, vec2(BUTTON_MIN_WIDTH, BUTTON_HEIGHT));
    for (rows, height) in heights {
        let top = label_top(whole, height);
        assert!(16.0 + button_icon_side(true) / 2.0 <= top, "{rows} line(s): the label starts at {top}");
    }
    assert!(button_icon_side(false) <= ICON_BUTTON_HEIGHT);
}

/// A button the app paints itself is drawn as the app resolves it after the pass: pressed, it
/// is published and counted.
#[test]
fn a_deferred_button_is_painted_as_the_app_resolves_it() {
    let ctx = crate::test_support::context();
    let t = Tokens::get();
    let mut on = button("a.on", true);
    on.app_paints = true;
    let row = Row {
        groups: vec![group("A", vec![on, button("a.off", true)])],
        labels: true,
        small_icons: false,
        icon_scale: Default::default(),
        accent: solidcraft_theme::TabAccent::for_ramp(&t, solidcraft_theme::AccentRamp::Main),
        exit: false,
        reveal: None,
        more_tip: "More",
        handles: HANDLES,
    };
    solidcraft_ui_registry::clear_handles();
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 400.0))), ..Default::default() };
    let mut deferred = Vec::new();
    crate::test_support::raw_frame(&ctx, input, |ui| {
        let out = show(ui, &row, Rect::from_min_size(pos2(0.0, 30.0), vec2(800.0, GROUP_HEIGHT + 1.0)), &mut |_| None);
        deferred = out.buttons.into_iter().filter_map(|d| d.deferred).collect();
        assert_eq!(deferred.len(), 1, "only the button the app paints is deferred");
        let look = DeferredLook {
            id: "a.on".into(),
            selected: true,
            kept: false,
            running: false,
            focus_ring: true,
            label: Some("On".into()),
            enabled: true,
            name: "On".into(),
            checkable: true,
            accent: solidcraft_theme::TabAccent::for_ramp(&t, solidcraft_theme::AccentRamp::Main),
        };
        paint_deferred(ui, deferred.drain(..).map(|d| (d, look.clone())).collect(), "t:ns");
    });
    assert!(solidcraft_ui_registry::rect_of("t:ns:pressed:a.on").is_some(), "the pressed button is published");
    assert_eq!(solidcraft_ui_registry::count_of("t:ns:pressed"), Some(1.0));
}

#[test]
fn split_button_parts_are_separated_without_overlap() {
    let ctx = crate::test_support::context();
    let t = Tokens::get();
    for labels in [true, false] {
        let mut split_btn = button("sketch.line", true);
        split_btn.split = Some(Split { key: "Line", title: "Line", name: "Line variants" });
        let row = Row {
            groups: vec![group("Create", vec![split_btn])],
            labels,
            small_icons: false,
            icon_scale: Default::default(),
            accent: solidcraft_theme::TabAccent::for_ramp(&t, solidcraft_theme::AccentRamp::Main),
            exit: false,
            reveal: None,
            more_tip: "More",
            handles: HANDLES,
        };
        solidcraft_ui_registry::clear_handles();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 200.0))), ..Default::default() };
        crate::test_support::raw_frame(&ctx, input, |ui| {
            let out = show(ui, &row, Rect::from_min_size(pos2(0.0, 30.0), vec2(300.0, GROUP_HEIGHT + 1.0)), &mut |_| None);
            assert_eq!(out.buttons.len(), 1);
            let drawn = &out.buttons[0];
            let split = drawn.split.as_ref().expect("split response");
            assert!(!drawn.rect.intersects(split.rect), "labels={labels}: main and dropdown rects must not overlap");
            if labels {
                assert!(drawn.rect.bottom() < split.rect.top(), "main button sits above dropdown button");
            } else {
                assert!(drawn.rect.right() < split.rect.left(), "main button sits left of dropdown button");
            }
            assert!(drawn.whole.contains_rect(drawn.rect));
            assert!(drawn.whole.contains_rect(split.rect));
        });
    }
}

/// #31460: a group's name that is wider than the group is shortened with an ellipsis and drawn
/// inside the group, with its arrow; a name that fits is drawn whole.
#[test]
fn a_group_name_wider_than_its_group_is_shortened_inside_the_group() {
    let ctx = crate::test_support::context();
    let t = Tokens::get();
    let long = "A GROUP NAME FAR WIDER THAN ONE BUTTON";
    let draw = |label: &'static str| {
        solidcraft_ui_registry::clear_handles();
        let mut one = group("G", vec![button("g.one", true)]);
        one.label = label;
        let row = Row {
            groups: vec![one, group("B", vec![button("b.on", true)])],
            labels: true,
            small_icons: false,
            icon_scale: Default::default(),
            accent: solidcraft_theme::TabAccent::for_ramp(&t, solidcraft_theme::AccentRamp::Main),
            exit: false,
            reveal: None,
            more_tip: "More",
            handles: HANDLES,
        };
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 400.0))), ..Default::default() };
        let output = crate::test_support::raw_frame(&ctx, input, |ui| {
            show(ui, &row, Rect::from_min_size(pos2(0.0, 30.0), vec2(600.0, GROUP_HEIGHT + 1.0)), &mut |_| None);
        });
        let group_rect = solidcraft_ui_registry::rect_of(&handle(HANDLES.group, "G")).expect("the group is drawn");
        let texts: Vec<(String, Rect)> =
            crate::test_support::text_shapes(&output).map(|s| (s.galley.text().to_string(), s.visual_bounding_rect())).collect();
        (group_rect, texts)
    };

    let (group_rect, texts) = draw(long);
    assert!(!texts.iter().any(|(text, _)| text == long), "the whole name does not fit a one-button group");
    let (name, at) = texts
        .iter()
        .find(|(text, _)| text.ends_with('…') && long.starts_with(text.trim_end_matches('…').trim_end()))
        .expect("the name is drawn shortened");
    assert!(name.chars().count() > 2, "some of the name is left: {name}");
    assert!(at.left() >= group_rect.left() && at.right() <= group_rect.right(), "{name} at {at:?} stays inside the group {group_rect:?}");

    let (group_rect, texts) = draw("FIT");
    let (_, at) = texts.iter().find(|(text, _)| text == "FIT").expect("a name that fits is drawn whole");
    assert!(at.left() >= group_rect.left() && at.right() <= group_rect.right());
}

/// #9083: a one-word button may be up to [`BUTTON_WORD_MAX_WIDTH`] wide. When room is short it
/// still narrows all the way to its minimum before any button goes into a drop-down, as buttons
/// up to [`BUTTON_MAX_WIDTH`] always did.
#[test]
fn a_one_word_button_narrows_to_its_minimum_before_buttons_drop() {
    let wide = ButtonSize { width: BUTTON_WORD_MAX_WIDTH, min_width: BUTTON_MIN_WIDTH };
    let small = ButtonSize { width: BUTTON_MIN_WIDTH, min_width: BUTTON_MIN_WIDTH };
    let panels = [PanelSize { buttons: vec![wide, small, small], gallery: false }];
    let minimum = panel_width(&[BUTTON_MIN_WIDTH; 3]) + PANEL_GAP;
    let plans = fit(&panels, minimum);
    assert_eq!(plans[0].fit, Fit::Buttons);
    assert_eq!(plans[0].shown, 3, "all three buttons stay on the panel");
    assert_eq!(plans[0].widths, [BUTTON_MIN_WIDTH; 3]);
    // With room to spare it keeps its full width.
    let roomy = fit(&panels, panel_width(&[BUTTON_WORD_MAX_WIDTH, BUTTON_MIN_WIDTH, BUTTON_MIN_WIDTH]) + PANEL_GAP);
    assert_eq!(roomy[0].widths, [BUTTON_WORD_MAX_WIDTH, BUTTON_MIN_WIDTH, BUTTON_MIN_WIDTH]);
}

#[test]
fn only_a_one_word_label_may_grow_past_the_wrap_width() {
    for label in ["Interference", "Perpendicular", "Schnittansicht", "新規コンポーネント"] {
        assert_eq!(button_max_width(label), BUTTON_WORD_MAX_WIDTH, "{label}");
    }
    for label in ["Finish Sketch", "Move/Copy", "Two\nLines", " Rectangular Pattern "] {
        assert_eq!(button_max_width(label), BUTTON_MAX_WIDTH, "{label}");
    }
}

/// #38925: with larger icons the buttons, cells and the row grow by as much, so an icon never
/// reaches a label, a neighbour or the group's name; at 100 % every size is the design's.
#[test]
fn larger_icons_grow_their_buttons_cells_and_row() {
    let plain = IconScale::default();
    assert_eq!((group_height(true, plain), group_height(false, plain)), (GROUP_HEIGHT, ICON_GROUP_HEIGHT));
    assert_eq!((button_height(true, plain), button_height(false, plain)), (BUTTON_HEIGHT, ICON_BUTTON_HEIGHT));
    for (scale, labels, small) in
        [1.0, 1.05, 1.5, 2.0].into_iter().flat_map(|s| [(s, true, false), (s, true, true), (s, false, false), (s, false, true)])
    {
        let icons = IconScale::new(scale);
        let label_row = group_height(labels, icons) - section_height(small) - (CARD_INSET - 1.0);
        assert!(button_height(labels, icons) >= icons.of(button_icon_side(labels)) + 4.0, "{scale}: the icon fits its button");
        assert!(2.0 + button_height(labels, icons) <= label_row + 2.0, "{scale}: the buttons end above the group's name");
        let cells: Vec<Rect> = (0..12).map(|i| gallery_cell(pos2(0.0, 0.0), i, labels, small, icons)).collect();
        let width = gallery_width(cells.len(), labels, small, icons);
        for (i, cell) in cells.iter().enumerate() {
            let at = format!("scale {scale}, labels {labels}, small {small}, cell {i} {cell:?}");
            assert!(cell.top() >= 0.0 && cell.bottom() <= label_row + 0.01, "{at} stays above the group's name at {label_row}");
            assert!(cell.right() <= width + 0.01, "{at} stays in its gallery, {width} wide");
            assert!(cell.height() >= CELL_ICON + cell_growth(labels, small, icons), "{at} holds its icon");
            assert!(cells.iter().skip(i + 1).all(|other| !cell.shrink(0.01).intersects(*other)), "{at} overlaps none");
        }
    }
}

/// A click just inside the grown button's edges runs it, and its label stays under the icon.
#[test]
fn a_ribbon_with_larger_icons_takes_clicks_over_the_whole_button() {
    let ctx = crate::test_support::context();
    let t = Tokens::get();
    let icons = IconScale::new(2.0);
    let draw = |time: f64, events: Vec<egui::Event>| {
        solidcraft_ui_registry::clear_handles();
        let row = Row {
            groups: vec![group("A", vec![button("a.one", true), button("a.two", true)])],
            labels: true,
            small_icons: false,
            icon_scale: icons,
            accent: solidcraft_theme::TabAccent::for_ramp(&t, solidcraft_theme::AccentRamp::Main),
            exit: false,
            reveal: None,
            more_tip: "More",
            handles: HANDLES,
        };
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 400.0))),
            time: Some(time),
            events,
            focused: true,
            ..Default::default()
        };
        let mut out = None;
        crate::test_support::raw_frame(&ctx, input, |ui| {
            out = Some(show(ui, &row, Rect::from_min_size(pos2(0.0, 30.0), vec2(1000.0, group_height(true, icons) + 1.0)), &mut |_| None));
        });
        out.unwrap()
    };
    let whole = draw(0.0, Vec::new()).buttons[0].whole;
    assert_eq!(whole.height(), BUTTON_HEIGHT + 28.0);
    assert!(whole.width() >= 56.0, "as wide as its icon: {whole:?}");
    assert_eq!(label_top(whole, 10.0), whole.top() + BUTTON_LABEL_TOP + 28.0);
    for (n, at) in [whole.left_top() + vec2(2.0, 2.0), whole.right_bottom() - vec2(2.0, 2.0)].into_iter().enumerate() {
        let time = 1.0 + n as f64;
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        draw(time, vec![egui::Event::PointerMoved(at)]);
        draw(time + 0.02, vec![press(true)]);
        let out = draw(time + 0.04, vec![press(false)]);
        assert!(matches!(&out.actions[..], [Action::Run { id, .. }] if id == "a.one"), "{at:?}: {:?}", out.actions);
    }
}
