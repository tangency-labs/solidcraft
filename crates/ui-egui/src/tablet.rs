//! Touch-sized SolidCraft application controls. The shared ribbon, commands and
//! navigation bar keep the same tools and lifecycles as the desktop workspace.

use crate::SolveApp;
use crate::modules::view_navigation::LINE_WIDTH;
use crate::ui_kit;
use egui::{Rect, pos2, vec2};
use solidcraft_theme::Tokens;

/// Application controls remain available on Home and in every workspace.
pub(crate) fn chrome(app: &SolveApp) -> bool {
    app.preferences.tablet_layout && !app.embedded && !app.embed_editor
}

fn target() -> f32 {
    Tokens::get().space_24 * 2.0
}

/// Native document controls use the same tablet shell as the shared touch host.
pub(crate) fn app_bar(app: &mut SolveApp, ui: &mut egui::Ui) {
    crate::tablet_workspace::app_bar(app, ui);
}

/// A small, always-visible row; the shared navigation bar still owns its menus and commands.
pub(crate) fn navigation_layout(content: Rect, shown: impl Fn(&crate::navigation_bar::Slot) -> bool) -> ui_kit::nav_bar_layout::BarLayout {
    let t = Tokens::get();
    let mut bar = ui_kit::nav_bar_layout::BarLayout {
        rect: Rect::NOTHING,
        slots: Vec::new(),
        overflow: Vec::new(),
        more: Rect::NOTHING,
        labels: false,
        values: false,
    };
    let slots: Vec<_> = ["fit", "home", LINE_WIDTH, "selection_mode", "visual_style", "display"]
        .into_iter()
        .filter_map(crate::navigation_bar::find)
        .filter(|slot| shown(slot))
        .collect();
    let height = target() + t.space_8 * 2.0;
    let room = content.width() - t.space_8 * 4.0;
    if !content.is_finite() || slots.is_empty() || room < target() || content.height() < height + t.space_8 * 2.0 {
        return bar;
    }
    let slot_width = |slot: &crate::navigation_bar::Slot| target() + if slot.kind == ui_kit::NavigationKind::Menu { t.space_12 } else { 0.0 };
    let total = slots.iter().map(|slot| slot_width(slot)).sum::<f32>() + t.space_4 * slots.len().saturating_sub(1) as f32;
    let more = total > room;
    let mut visible = slots.len();
    let mut used = total;
    if more {
        visible = 0;
        used = target();
        for slot in &slots {
            let extra = slot_width(slot) + t.space_4;
            if used + extra > room {
                break;
            }
            used += extra;
            visible += 1;
        }
    }
    let width = used + t.space_8 * 2.0;
    bar.rect = Rect::from_min_size(pos2(content.center().x - width / 2.0, content.bottom() - height - t.space_8), vec2(width, height));
    let mut x = bar.rect.left() + t.space_8;
    for (index, slot) in slots.into_iter().enumerate() {
        if index < visible {
            let width = slot_width(slot);
            let at = pos2(x, bar.rect.top() + t.space_8);
            bar.slots.push((slot, Rect::from_min_size(at, vec2(width, target()))));
            x += width + t.space_4;
        } else {
            bar.overflow.push(slot);
        }
    }
    if more {
        bar.more = Rect::from_min_size(pos2(x, bar.rect.top() + t.space_8), vec2(target(), target()));
    }
    bar
}

#[cfg(test)]
mod tests {
    use crate::scenario::Harness;

    fn harness() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.tablet_layout = true;
        h.frames(5);
        h
    }

    #[test]
    fn tablet_layout_toggle_preserves_saved_desktop_panel_choices() {
        let mut h = harness();
        h.app.preferences.tablet_layout = false;
        h.app.preferences.ribbon_tabs_only = true;
        h.frames(5);
        let panels = crate::panel_runtime::preferences_value(&h.app);
        let visibility = (h.app.ui.show_browser, h.app.ui.show_timeline);
        h.app.preferences.tablet_layout = true;
        h.frames(5);
        assert_eq!(crate::panel_runtime::preferences_value(&h.app), panels);
        assert_eq!((h.app.ui.show_browser, h.app.ui.show_timeline), visibility);
        h.app.preferences.tablet_layout = false;
        h.frames(5);
        assert_eq!(crate::panel_runtime::preferences_value(&h.app), panels);
        assert_eq!((h.app.ui.show_browser, h.app.ui.show_timeline), visibility);
        assert!(crate::toolbar::tabs_only(&h.app));
        assert!(!h.app.shell.cards.is_empty());
    }
}
