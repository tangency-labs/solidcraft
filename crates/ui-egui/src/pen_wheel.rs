//! The pen wheel: a pen's right-click in the view opens the view's menu as a ring of big wedges
//! round the pen tip instead of a list, when Preferences > Pen & Touch says so (the default).
//!
//! By default the wedges are the menu's own rows ([`crate::context_menu::items`]). Flyouts and
//! overflow sit behind More, which opens the usual list at the same point. Preferences can
//! replace seven positions with fixed commands; customized wheels reserve the eighth for More.
//! Two ways to choose: press, move toward a wedge and
//! let go (a flick), or let go first and tap a wedge. A tap outside the ring or in its centre
//! closes it, and so does Esc. A mouse or a finger keeps the menu as it was.

use crate::input_sources::Source;
use crate::ui_kit::{Container, Item, Menu, Surface};
use crate::{SolveApp, tr};
use egui::{Pos2, Rect, Vec2, vec2};

/// The wheel's slots, clockwise from the top: the ring's eight.
const SLOTS: usize = 8;
/// Customized layouts reserve the eighth sector for the full menu.
pub(crate) const EDITABLE_SLOTS: usize = SLOTS - 1;
/// Travel shorter than this leaves the wheel open for a tap.
const DEAD_ZONE: f32 = 36.0;
/// The ring's hole, where a tap closes the wheel.
const HOLE: f32 = 56.0;
/// The More wedge's id: it opens the list instead of running anything.
pub(crate) const MORE: &str = "ui.penWheelMore";

/// An open wheel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Wheel {
    /// The opening button is still down: moving to a wedge and letting go picks it.
    pub flick: bool,
}

/// What a frame's input does to an open wheel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Step {
    Stay,
    Pick(usize),
    Close,
}

/// A right-click now comes from a pen (its tip, a button or its eraser) and opens the wheel.
pub(crate) fn wants(app: &SolveApp) -> bool {
    app.preferences.pen_wheel && matches!(app.pointers.latest(), Some((Source::Pen | Source::Eraser, _)))
}

pub(crate) fn is_open(app: &SolveApp) -> bool {
    app.menu.wheel.is_some() && app.viewport.context_menu.is_some()
}

/// Open the view's menu at `at` as the wheel. `flick`: the button that opened it is still down.
pub(crate) fn open(app: &mut SolveApp, at: Pos2, held: crate::tool_modifiers::Held, flick: bool) {
    crate::context_menu::open(app, at, held);
    if app.viewport.context_menu == Some(at) && app.menu.target == crate::context_menu::Target::Viewport {
        app.menu.wheel = Some(Wheel { flick });
        app.menu.radial = false;
    }
}

/// The wedges for a menu's rows: the rows that run something, in order, with a More wedge in the
/// last slot when anything is left over (a flyout, a disabled row, or too many rows).
pub(crate) fn wedges(list: &[Item], more: &str) -> Vec<Item> {
    let rows = || list.iter().filter(|i| !i.is_sep() && !i.is_heading());
    let mut runs: Vec<Item> = rows().filter(|i| i.enabled && i.children.is_empty()).cloned().collect();
    if runs.len() < rows().count() || runs.len() > SLOTS {
        runs.truncate(SLOTS - 1);
        runs.push(crate::context_menu::act(MORE, more, "dots"));
    }
    runs
}

/// The open wheel is a ring of the user's own (#40381): its tools and nothing else, without the
/// pen's fixed slots.
fn own_ring(app: &SolveApp) -> bool {
    matches!(app.menu.target, crate::context_menu::Target::Ring { .. })
}

/// Resolve saved slots against this selection. An untouched layout retains the original wheel,
/// including its variable number of wedges. Custom layouts always keep seven positions and More.
fn configured_wedges(app: &SolveApp, list: &[Item], more: &str) -> Vec<Item> {
    if own_ring(app) {
        return list.to_vec();
    }
    let slots = &app.preferences.pen_wheel_slots;
    if slots.iter().all(Option::is_none) {
        return wedges(list, more);
    }
    let selection = wedges(list, more);
    let mut result: Vec<Item> = slots
        .iter()
        .enumerate()
        .map(|(position, command)| match command {
            Some(id) => fixed_wedge(app, id),
            None => selection
                .get(position)
                .filter(|item| item.id != MORE)
                .cloned()
                .unwrap_or_else(|| crate::context_menu::act("ui.penWheelEmpty", tr!(app, "prefs.pen.wheel_selection"), "").on(false)),
        })
        .collect();
    result.push(crate::context_menu::act(MORE, more, "dots"));
    result
}

/// Fixed commands use the same registry availability and labels as toolbar buttons.
fn fixed_wedge(app: &SolveApp, id: &str) -> Item {
    let Some(command) = solidcraft_engine::find_command(id) else {
        return crate::context_menu::act(id, id, "").on(false);
    };
    crate::context_menu::cmd(app, id, command.label)
}

/// Move a saved slot one position without accepting out-of-range indices from callers.
pub(crate) fn reorder(slots: &mut [Option<String>; EDITABLE_SLOTS], from: usize, to: usize) {
    if from < slots.len() && to < slots.len() && from.abs_diff(to) == 1 {
        slots.swap(from, to);
    }
}

/// The slot under `offset` from the centre, on the ring or past it in its direction.
fn slot(offset: Vec2) -> Option<usize> {
    if offset.length() < HOLE { None } else { Menu::marking_sector(offset) }
}

/// A flick must move from the press, even when the displayed wheel was moved away from an edge.
fn flick_offset(pointer: Option<Pos2>, press: Pos2, center: Pos2) -> Option<Vec2> {
    let from = |p: Pos2| (f64::from(p.x), f64::from(p.y));
    pointer.filter(|&p| solidcraft_viewport::moved_past(from(p), from(press), f64::from(DEAD_ZONE))).map(|p| p - center)
}

/// What this frame's input does. `offset`: the pointer from the centre. `released`: the opening
/// button was let go. `tapped`: a tap (a primary press) landed. `slots`: how many wedges there are.
pub(crate) fn step(wheel: &mut Wheel, offset: Option<Vec2>, released: bool, tapped: bool, slots: usize) -> Step {
    let filled = |k: usize| (k < slots).then_some(k);
    if wheel.flick {
        if !released {
            return Step::Stay;
        }
        wheel.flick = false;
        // Let go near the centre: the wheel stays for a tap.
        return match offset.and_then(slot) {
            Some(k) => filled(k).map_or(Step::Close, Step::Pick),
            None => Step::Stay,
        };
    }
    if !tapped {
        return Step::Stay;
    }
    match offset.filter(|o| o.length() <= crate::ui_kit::RADIAL_RADIUS).and_then(slot).and_then(filled) {
        Some(k) => Step::Pick(k),
        None => Step::Close,
    }
}

/// Draw the open wheel and act on this frame's input: `Some(item)` was picked.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context, at: Pos2, list: &[Item]) -> Option<Item> {
    let id = egui::Id::unique("sc_pen_wheel");
    if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        Menu::dismiss(ctx, id);
        crate::context_menu::close(app);
        return None;
    }
    let wedges = configured_wedges(app, list, tr!(app, "ui.app_bar_more"));
    let center = Menu::marking_center(at, ctx.content_rect());
    let pointer = ctx.input(|i| i.pointer.latest_pos());
    let offset = pointer.map(|p| p - center);
    let mut wheel = app.menu.wheel.unwrap_or_default();
    let choice_offset = if wheel.flick { flick_offset(pointer, at, center) } else { offset.filter(|o| o.length() <= crate::ui_kit::RADIAL_RADIUS) };
    let hot = choice_offset.and_then(slot).filter(|k| *k < wedges.len());
    let radius = crate::ui_kit::RADIAL_RADIUS + solidcraft_theme::Tokens::get().space_4;
    let ring = Rect::from_center_size(center, vec2(radius * 2.0, radius * 2.0));
    let area =
        Container::new(ctx, Surface::Popup).area(id).kind(egui::UiKind::Menu).fixed_pos(ring.min).order(egui::Order::Foreground).show(ctx, |ui| {
            let _ = ui.allocate_exact_size(ring.size(), egui::Sense::click());
            // Picks come from `step`, so a flick and a tap pick the same way.
            let _ = crate::ui_kit::radial_menu(ui, center, &wedges, hot);
        });
    let (released, tapped) =
        ctx.input(|i| (i.pointer.button_released(egui::PointerButton::Secondary), i.pointer.button_pressed(egui::PointerButton::Primary)));
    Menu::record_open(ctx, id, area.response.rect, area.response.layer_id);
    let step = step(&mut wheel, choice_offset, released, tapped, wedges.len());
    app.menu.wheel = Some(wheel);
    match step {
        Step::Stay => None,
        Step::Close => {
            Menu::dismiss(ctx, id);
            crate::context_menu::close(app);
            None
        }
        Step::Pick(k) => {
            let item = wedges.get(k).filter(|item| item.enabled).cloned()?;
            if item.id == MORE {
                // Keep menu ownership until the usual list draws on the next frame.
                app.menu.wheel = None;
                return None;
            }
            Menu::dismiss(ctx, id);
            crate::context_menu::close(app);
            if !own_ring(app)
                && let Some(command) = app.preferences.pen_wheel_slots.get(k).cloned().flatten()
            {
                app.start(&command);
                return None;
            }
            Some(item)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    fn rows(n: usize) -> Vec<Item> {
        (0..n).map(|i| crate::context_menu::act(&format!("ui.row{i}"), &format!("Row {i}"), "")).collect()
    }

    #[test]
    fn default_slots_preserve_every_original_wedge() {
        let app = SolveApp::new(Default::default(), Default::default());
        for n in [0, 1, 7, 8, 9, 20] {
            let mut list = rows(n);
            for extra in [None, Some(Item::action("ui.off", "Off", "").on(false)), Some(Item::submenu("ui.group", "Group", "", rows(2)))] {
                if let Some(extra) = extra {
                    list.push(extra);
                }
                let actual = configured_wedges(&app, &list, "More");
                let expected = wedges(&list, "More");
                assert_eq!(actual, expected);
            }
        }
    }

    #[test]
    fn fixed_slot_uses_its_command_and_keeps_more_and_positions() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.preferences.pen_wheel_slots[0] = Some("view.perspective".into());
        let result = configured_wedges(&app, &rows(2), "More");
        assert_eq!(result.len(), 8);
        assert_eq!(result[0].id, "view.perspective");
        assert!(result[0].enabled);
        assert_eq!(result[1].id, "ui.row1");
        assert!(!result[2].enabled);
        assert_eq!(result[7].id, MORE);
        assert!(result[7].enabled);
    }

    #[test]
    fn fixed_command_unavailable_for_selection_stays_visible_and_disabled() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.preferences.pen_wheel_slots[0] = Some("sketch.line".into());
        app.preferences.pen_wheel_slots[1] = Some("future.unknown".into());
        let result = configured_wedges(&app, &[], "More");
        assert_eq!(result[0].id, "sketch.line");
        assert!(!result[0].enabled);
        assert_eq!(result[1].id, "future.unknown");
        assert!(!result[1].enabled);
    }

    #[test]
    fn saved_slots_reorder_in_both_directions_and_ignore_invalid_moves() {
        let mut slots: [Option<String>; EDITABLE_SLOTS] = Default::default();
        let mut prefs = crate::prefs::Prefs::default();
        prefs.pen_wheel_slots[0] = Some("edit.undo".into());
        slots.clone_from(&prefs.pen_wheel_slots);
        reorder(&mut slots, 0, 1);
        assert_eq!(slots[1].as_deref(), Some("edit.undo"));
        assert_eq!(slots[0], None);
        reorder(&mut slots, 1, 0);
        assert_eq!(slots, prefs.pen_wheel_slots);
        reorder(&mut slots, 0, usize::MAX);
        reorder(&mut slots, usize::MAX, 0);
        reorder(&mut slots, 0, 6);
        assert_eq!(slots, prefs.pen_wheel_slots);
    }

    #[test]
    fn old_preferences_load_with_original_wheel_and_slots_roundtrip() {
        let prefs: crate::prefs::Prefs = serde_json::from_value(serde_json::json!({"pen_wheel":false,"touchscreen_navigation":true})).unwrap();
        assert!(!prefs.pen_wheel);
        assert!(prefs.touchscreen_navigation);
        assert!(prefs.pen_wheel_slots.iter().all(Option::is_none));
        let mut saved = prefs;
        saved.pen_wheel_slots[3] = Some("edit.undo".into());
        let loaded: crate::prefs::Prefs = serde_json::from_value(serde_json::to_value(&saved).unwrap()).unwrap();
        assert_eq!(loaded, saved);
    }

    #[test]
    fn wedges_take_the_rows_that_run_and_put_the_rest_behind_more() {
        let ids = |w: Vec<Item>| w.into_iter().map(|i| i.id).collect::<Vec<_>>();
        // Eight rows fill the wheel; nothing is left for More.
        assert_eq!(ids(wedges(&rows(8), "More")), (0..8).map(|i| format!("ui.row{i}")).collect::<Vec<_>>());
        // Nine: seven and More.
        let nine = ids(wedges(&rows(9), "More"));
        assert_eq!(nine.len(), 8);
        assert_eq!(nine[6], "ui.row6");
        assert_eq!(nine[7], MORE);
        // Separators and headings take no wedge; a flyout or a disabled row goes behind More.
        let mut list = rows(3);
        list.insert(1, Item::sep());
        list.insert(0, Item::heading("Body"));
        list.push(crate::context_menu::act("ui.off", "Off", "").on(false));
        list.push(Item::submenu("ui.appearance", "Appearance", "", rows(2)));
        assert_eq!(ids(wedges(&list, "More")), ["ui.row0", "ui.row1", "ui.row2", MORE]);
    }

    #[test]
    fn a_flick_picks_where_the_pen_lets_go_and_a_short_one_leaves_the_wheel_for_a_tap() {
        let up = vec2(0.0, -100.0);
        let right = vec2(100.0, 0.0);
        // Held: nothing happens yet, wherever the pen is.
        let mut wheel = Wheel { flick: true };
        assert_eq!(step(&mut wheel, Some(right), false, false, 8), Step::Stay);
        // Let go to the right: the slot clockwise a quarter turn from the top.
        assert_eq!(step(&mut wheel, Some(right), true, false, 8), Step::Pick(2));
        // Let go past the ring still picks in that direction.
        let mut wheel = Wheel { flick: true };
        assert_eq!(step(&mut wheel, Some(up * 4.0), true, false, 8), Step::Pick(0));
        // Let go toward a slot with no wedge closes.
        let mut wheel = Wheel { flick: true };
        assert_eq!(step(&mut wheel, Some(-right), true, false, 3), Step::Close);
        // Let go near the centre: it stays, and the next tap on a wedge picks it.
        let mut wheel = Wheel { flick: true };
        assert_eq!(step(&mut wheel, Some(vec2(5.0, 5.0)), true, false, 8), Step::Stay);
        assert!(!wheel.flick);
        assert_eq!(step(&mut wheel, Some(up), false, false, 8), Step::Stay);
        assert_eq!(step(&mut wheel, Some(up), false, true, 8), Step::Pick(0));
    }

    #[test]
    fn flick_highlight_and_release_share_the_hole_boundary() {
        for distance in [35.0, 36.0, 45.0, 55.0, 56.0, 100.0] {
            let offset = vec2(distance, 0.0);
            let hot = slot(offset);
            let mut wheel = Wheel { flick: true };
            assert_eq!(step(&mut wheel, Some(offset), true, false, 8), hot.map_or(Step::Stay, Step::Pick));
        }
    }

    #[test]
    fn a_pen_wheel_clamped_at_an_edge_needs_movement_from_the_press() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0));
        for press in [pos2(1.0, 1.0), pos2(1279.0, 719.0)] {
            let center = Menu::marking_center(press, screen);
            assert!(center.distance(press) > DEAD_ZONE);
            let mut wheel = Wheel { flick: true };
            assert_eq!(step(&mut wheel, flick_offset(Some(press), press, center), true, false, 8), Step::Stay);
            assert_eq!(step(&mut wheel, Some(vec2(100.0, 0.0)), false, true, 8), Step::Pick(2));
        }
    }

    #[test]
    fn a_tap_outside_the_ring_or_in_its_hole_closes_the_wheel() {
        for offset in [vec2(0.0, 0.0), vec2(0.0, -200.0), vec2(f32::NAN, 0.0)] {
            let mut wheel = Wheel { flick: false };
            assert_eq!(step(&mut wheel, Some(offset), false, true, 8), Step::Close, "{offset:?}");
        }
        let mut wheel = Wheel { flick: false };
        assert_eq!(step(&mut wheel, None, false, true, 8), Step::Close);
    }
}
