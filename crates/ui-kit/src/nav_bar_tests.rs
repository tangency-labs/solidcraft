//! The bar component driven with plain data, no app: what each click returns.
use super::*;
use crate::{NAV_BEHIND_PICTURE, NavigationEdge, NavigationIdle, NavigationKind};
use egui::{Event, PointerButton, RawInput, vec2};

fn slot(index: usize, id: &'static str, kind: NavigationKind, x: f32) -> SlotView<'static> {
    SlotView {
        index,
        id,
        kind,
        icon: id,
        text: id.to_owned(),
        name: id.to_owned(),
        tip: id.to_owned(),
        key: None,
        selected: false,
        enabled: true,
        hidden: false,
        show_text: false,
        rect: Rect::from_min_size(pos2(x, 304.0), vec2(26.0, 26.0)),
        alias: None,
        dot: false,
        context: Vec::new(),
    }
}

/// Fit and Styles on the bar; Zoom and View folded into More.
fn bar() -> Bar<'static> {
    Bar {
        rect: Rect::from_min_size(pos2(90.0, 300.0), vec2(110.0, 34.0)),
        size: Default::default(),
        edge: NavigationEdge::Bottom,
        idle: NavigationIdle::Always,
        behind: NAV_BEHIND_PICTURE,
        active: false,
        slots: vec![
            slot(0, "fit", NavigationKind::Action, 100.0),
            SlotView { alias: Some("test:styles"), ..slot(1, "styles", NavigationKind::Menu, 134.0) },
        ],
        overflow: vec![slot(2, "zoom", NavigationKind::Action, 0.0), slot(3, "view", NavigationKind::Menu, 0.0)],
        more: Rect::from_min_size(pos2(168.0, 304.0), vec2(26.0, 26.0)),
        labels: Default::default(),
    }
}

/// Styles closes on a pick; View stays open and has a submenu.
fn menu(id: &str) -> Menu {
    match id {
        "styles" => Menu { entries: vec![crate::Item::action("wire", "Wire", "").alias("test:wire")], close_on_pick: true },
        "view" => Menu {
            entries: vec![
                crate::Item::heading("Show"),
                crate::Item::action("grid", "Grid", "").alias("test:grid"),
                crate::Item::sep(),
                crate::Item::submenu("preset", "Preset", "", vec![crate::Item::action("fast", "Fast", "").alias("test:fast")]).alias("test:preset"),
            ],
            close_on_pick: false,
        },
        _ => Menu::default(),
    }
}

struct Rig {
    ctx: egui::Context,
    bar: Bar<'static>,
}

impl Rig {
    fn new() -> Rig {
        let rig = Rig { ctx: crate::test_support::context(), bar: bar() };
        rig.frame(Vec::new());
        rig
    }

    fn frame(&self, events: Vec<Event>) -> Option<NavAction> {
        solidcraft_ui_registry::clear_handles();
        let mut action = None;
        crate::test_support::raw_frame(
            &self.ctx,
            RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 400.0))), events, focused: true, ..Default::default() },
            |ui| action = show(ui, &self.bar, menu),
        );
        action
    }

    /// A press and release of `button` at `at`, then two quiet frames so a popup it opened is
    /// measured and placed: what the release returned.
    fn click_with(&self, at: egui::Pos2, button: PointerButton) -> Option<NavAction> {
        let press = |pressed| vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button, pressed, modifiers: Default::default() }];
        self.frame(vec![Event::PointerMoved(at)]);
        let action = self.frame(press(true)).or(self.frame(press(false)));
        self.frame(Vec::new());
        self.frame(Vec::new());
        action
    }

    fn click(&self, at: egui::Pos2) -> Option<NavAction> {
        self.click_with(at, PointerButton::Primary)
    }

    fn click_target(&self, name: &str) -> Option<NavAction> {
        let at = solidcraft_ui_registry::rect_of(name).expect("the target is drawn").center();
        self.click(at)
    }

    fn drawn(&self, name: &str) -> bool {
        solidcraft_ui_registry::rect_of(name).is_some()
    }
}

#[test]
fn a_slot_or_a_row_of_its_menu_is_returned_and_a_closing_menu_closes() {
    let rig = Rig::new();
    assert_eq!(rig.click(pos2(113.0, 317.0)), Some(NavAction::Slot("fit".into())), "an action slot is returned, not run");
    assert_eq!(rig.click(pos2(147.0, 317.0)), None, "a menu slot opens its menu");
    assert_eq!(solidcraft_ui_registry::handle_at("test:styles"), Some(pos2(147.0, 317.0)), "a slot's alias names it too");
    assert_eq!(rig.click_target("test:wire"), Some(NavAction::Item { menu: "styles".into(), item: "wire".into() }));
    assert!(!rig.drawn("test:wire"), "a pick closes a menu that asks for it");
}

#[test]
fn more_returns_a_folded_slot_and_opens_a_folded_menu_that_stays_open() {
    let rig = Rig::new();
    assert_eq!(rig.click_target("nav:more"), None);
    assert_eq!(rig.click_target("nav:slot:zoom"), Some(NavAction::Slot("zoom".into())), "a folded slot is returned");
    assert!(!rig.drawn("nav:slot:zoom"), "and More closes");
    rig.click_target("nav:more");
    assert_eq!(rig.click_target("nav:slot:view"), None, "a folded menu slot opens its menu");
    assert!(rig.drawn("test:grid") && rig.drawn("nav:slot:zoom"), "the shared submenu keeps More visible beside View");
    assert_eq!(rig.click_target("test:grid"), Some(NavAction::Item { menu: "view".into(), item: "grid".into() }));
    assert!(rig.drawn("test:grid"), "a menu that does not close on a pick stays open");
    assert_eq!(rig.click_target("test:preset"), None, "a row with a submenu opens it");
    assert_eq!(rig.click_target("test:fast"), Some(NavAction::Item { menu: "view".into(), item: "fast".into() }), "a submenu row by its own id");
}

#[test]
fn the_context_menus_return_customise_hide_reset_and_remove_with_the_slot_index() {
    let rig = Rig::new();
    for (id, item) in [("customise", ContextItem::Customise), ("hide", ContextItem::Hide), ("reset", ContextItem::Reset)] {
        rig.click_with(pos2(94.0, 317.0), PointerButton::Secondary);
        assert!(!rig.drawn("nav:context:remove"), "the bar's own menu");
        assert_eq!(rig.click_target(&format!("nav:context:{id}")), Some(NavAction::Context(item)));
    }
    rig.click_with(pos2(147.0, 317.0), PointerButton::Secondary);
    assert!(!rig.drawn("nav:context:hide"), "a slot's menu");
    assert_eq!(rig.click_target("nav:context:remove"), Some(NavAction::Context(ContextItem::Remove(1))), "removes the slot at its stored index");
    rig.click_target("nav:more");
    rig.frame(vec![Event::PointerMoved(pos2(0.0, 0.0))]);
    let folded = solidcraft_ui_registry::rect_of("nav:slot:view").expect("More is open").center();
    rig.click_with(folded, PointerButton::Secondary);
    assert_eq!(rig.click_target("nav:context:remove"), Some(NavAction::Context(ContextItem::Remove(3))), "a folded slot too");
}

#[test]
fn removing_a_menu_trigger_discards_its_open_state() {
    let mut rig = Rig::new();
    rig.click_target("nav:slot:styles");
    assert!(rig.drawn("test:wire"));
    rig.bar.slots.retain(|slot| slot.id != "styles");
    rig.bar.more = Rect::NOTHING;
    rig.bar.overflow.clear();
    rig.frame(Vec::new());
    assert!(!rig.drawn("test:wire"));
    rig.bar.slots.push(SlotView { alias: Some("test:styles"), ..slot(1, "styles", NavigationKind::Menu, 134.0) });
    rig.frame(Vec::new());
    rig.click_target("nav:slot:styles");
    assert!(rig.drawn("test:wire"), "the returning trigger opens on its first click");
}

#[test]
fn an_empty_folded_menu_never_dispatches_as_an_action_slot() {
    let mut rig = Rig::new();
    rig.bar.overflow.push(slot(4, "empty", NavigationKind::Menu, 0.0));
    rig.click_target("nav:more");
    assert_eq!(rig.click_target("nav:slot:empty"), None);
    assert!(rig.drawn("nav:slot:zoom"), "an empty menu leaves More open");
}

#[test]
fn dragging_another_widget_over_the_bar_keeps_it_idle_and_quiet() {
    let t = solidcraft_theme::Tokens::get();
    let ctx = crate::test_support::context();
    let mut test_bar = bar();
    test_bar.idle = NavigationIdle::Fade;
    test_bar.slots[0].tip = "Fit tip".to_owned();
    let fit_rect = test_bar.slots[0].rect;
    let surface_rect = test_bar.rect;
    let grip_rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(40.0, 24.0));

    let run = |events: Vec<Event>, time: f64| {
        crate::test_support::raw_frame(
            &ctx,
            RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 400.0))),
                events,
                focused: true,
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                ui.interact(grip_rect, ui.make_persistent_id("external_drag"), egui::Sense::drag());
                show(ui, &test_bar, menu);
            },
        )
    };
    let surface_alpha = |out: &egui::FullOutput| -> u8 {
        let mut alpha = 0;
        for clipped in &out.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Rect(r) = shape
                    && r.rect == surface_rect
                    && r.fill.a() > 0
                {
                    alpha = r.fill.a();
                }
            });
        }
        alpha
    };
    let slot_has_hover_fill = |out: &egui::FullOutput| -> bool {
        let mut found = false;
        for clipped in &out.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Rect(r) = shape
                    && r.rect == fit_rect
                    && r.fill == t.nav_hover
                {
                    found = true;
                }
            });
        }
        found
    };
    let tip_shown = |out: &egui::FullOutput| -> bool {
        let mut found = false;
        for clipped in &out.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Text(text) = shape
                    && text.galley.job.text.contains("Fit tip")
                {
                    found = true;
                }
            });
        }
        found
    };

    // 1. Idle frame away from the bar: faded surface alpha, no hover.
    let idle_out = run(vec![Event::PointerMoved(pos2(10.0, 10.0))], 0.0);
    let idle_alpha = surface_alpha(&idle_out);
    assert!(idle_alpha > 0, "surface should paint at idle alpha");
    assert!(!slot_has_hover_fill(&idle_out));

    // 2. Normal hover wakes the bar and highlights the slot.
    let hover_out = run(vec![Event::PointerMoved(fit_rect.center())], 0.1);
    let active_alpha = surface_alpha(&hover_out);
    assert!(active_alpha > idle_alpha, "normal hover wakes the bar ({active_alpha} > {idle_alpha})");
    assert!(slot_has_hover_fill(&hover_out), "normal hover highlights the slot");
    assert_eq!(hover_out.platform_output.cursor_icon, egui::CursorIcon::PointingHand);

    // Return to idle away from the bar before starting the external drag.
    let _ = run(vec![Event::PointerMoved(grip_rect.center())], 0.2);

    // 3. Start dragging the unrelated widget and drag it over `fit`, holding past NAV_TOOLTIP_DELAY.
    let _ = run(crate::test_support::pointer(grip_rect.center(), true), 0.3);
    for step in 1..=3 {
        let drag_out = run(vec![Event::PointerMoved(fit_rect.center())], 0.3 + 0.5 * step as f64);
        assert_eq!(surface_alpha(&drag_out), idle_alpha, "dragging over bar must keep idle alpha (step {step})");
        assert!(!slot_has_hover_fill(&drag_out), "dragging over bar must not highlight slot (step {step})");
        assert!(!tip_shown(&drag_out), "dragging over bar must not show tooltip (step {step})");
        assert_ne!(drag_out.platform_output.cursor_icon, egui::CursorIcon::PointingHand);
    }

    // 4. Release while pointer sits on `fit`: the `drag_stopped` frame stays idle too.
    let release_out = run(crate::test_support::pointer(fit_rect.center(), false), 2.0);
    assert_eq!(surface_alpha(&release_out), idle_alpha, "release frame must stay idle");
    assert!(!slot_has_hover_fill(&release_out), "release frame must not flash slot hover");
    assert_ne!(release_out.platform_output.cursor_icon, egui::CursorIcon::PointingHand);

    // 5. Next settled frame with pointer still on `fit`: normal hover resumes.
    let settled_out = run(Vec::new(), 2.1);
    assert_eq!(surface_alpha(&settled_out), active_alpha, "normal hover resumes after drag settles");
    assert!(slot_has_hover_fill(&settled_out));
}
