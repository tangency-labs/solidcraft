//! The pen wheel: a pen's right-click in the view opens the view's menu as a ring of big wedges
//! round the pen tip instead of a list, when Preferences > Pen & Touch says so (the default).
//!
//! The wedges are the menu's own rows ([`crate::context_menu::items`]), so the wheel offers what
//! the menu offers. Rows that open a flyout, and rows past the seventh, sit behind a More wedge
//! that opens the usual list at the same point. Two ways to choose: press, move toward a wedge and
//! let go (a flick), or let go first and tap a wedge. A tap outside the ring or in its centre
//! closes it, and so does Esc. A mouse or a finger keeps the menu as it was.

use crate::input_sources::Source;
use crate::ui_kit::{Container, Item, Menu, Surface};
use crate::{SolveApp, tr};
use egui::{Pos2, Rect, Vec2, vec2};

/// The wheel's slots, clockwise from the top: the ring's eight.
const SLOTS: usize = 8;
/// A flick shorter than this lets go in the centre: the wheel stays open for a tap.
const DEAD_ZONE: f32 = 36.0;
/// The ring's hole, where a tap closes the wheel.
const HOLE: f32 = 56.0;
/// The More wedge's id: it opens the list instead of running anything.
pub(crate) const MORE: &str = "ui.penWheelMore";

/// An open wheel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Wheel {
    /// The button that opened it is still down: letting go away from the centre picks.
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

/// The slot under `offset` from the centre, on the ring or past it in its direction.
fn slot(offset: Vec2) -> Option<usize> {
    if offset.length() < HOLE { None } else { Menu::marking_sector(offset) }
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
        return match offset.filter(|o| o.length() >= DEAD_ZONE).and_then(Menu::marking_sector) {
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
    let wedges = wedges(list, tr!(app, "ui.app_bar_more"));
    let center = Menu::marking_center(at, ctx.content_rect());
    let pointer = ctx.input(|i| i.pointer.latest_pos());
    let offset = pointer.map(|p| p - center);
    let hot = offset.and_then(slot).filter(|k| *k < wedges.len());
    let radius = crate::ui_kit::RADIAL_RADIUS + solidcraft_theme::Tokens::get().space_4;
    let ring = Rect::from_center_size(center, vec2(radius * 2.0, radius * 2.0));
    Container::new(ctx, Surface::Popup)
        .area(egui::Id::unique("sc_pen_wheel"))
        .kind(egui::UiKind::Menu)
        .fixed_pos(ring.min)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let _ = ui.allocate_exact_size(ring.size(), egui::Sense::click());
            // Picks come from `step`, so a flick and a tap pick the same way.
            let _ = crate::ui_kit::radial_menu(ui, center, &wedges, hot);
        });
    let (released, tapped) =
        ctx.input(|i| (i.pointer.button_released(egui::PointerButton::Secondary), i.pointer.button_pressed(egui::PointerButton::Primary)));
    let mut wheel = app.menu.wheel.unwrap_or_default();
    let step = step(&mut wheel, offset, released, tapped, wedges.len());
    app.menu.wheel = Some(wheel);
    match step {
        Step::Stay => None,
        Step::Close => {
            crate::context_menu::close(app);
            None
        }
        Step::Pick(k) => {
            let item = wedges.get(k).filter(|item| item.enabled).cloned()?;
            if item.id == MORE {
                // The usual list, at the same point.
                app.menu.wheel = None;
                return None;
            }
            crate::context_menu::close(app);
            Some(item)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(n: usize) -> Vec<Item> {
        (0..n).map(|i| crate::context_menu::act(&format!("ui.row{i}"), &format!("Row {i}"), "")).collect()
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
    fn a_tap_outside_the_ring_or_in_its_hole_closes_the_wheel() {
        for offset in [vec2(0.0, 0.0), vec2(0.0, -200.0), vec2(f32::NAN, 0.0)] {
            let mut wheel = Wheel { flick: false };
            assert_eq!(step(&mut wheel, Some(offset), false, true, 8), Step::Close, "{offset:?}");
        }
        let mut wheel = Wheel { flick: false };
        assert_eq!(step(&mut wheel, None, false, true, 8), Step::Close);
    }
}
