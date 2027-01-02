//! Measured single-row navigation bar. Commands own all view changes.
use crate::SolveApp;
pub(crate) use crate::modules::view_navigation::canvas_caps;
use crate::modules::view_navigation::{
    ISOLATE, LINE_WIDTH, SELECTION_MODE, SHEET_ZOOM, isolating, live_preferences, own_pick, projection_locked, shows, slot_icon,
};
use crate::nav_bar::{self, Bar, BarLabels, ContextItem, NavAction, SlotView};
use crate::navigation::NavCaps;
use crate::navigation_bar::{self, MenuDisplay, Slot};
use crate::ui_intent::{Act, Described, Intent, Node, NodeKind, Phase, ValueData, ValueNode};
use crate::ui_kit::nav_bar_layout::{BarLayout, measure};
use crate::ui_kit::present::view_navigation as presenter;
use crate::ui_kit::{self, NavigationEdge, NavigationKind};
use egui::{Rect, vec2};
use solidcraft_theme::Tokens;

pub(crate) fn measured(app: &SolveApp, ctx: &egui::Context, content: Rect) -> BarLayout {
    let t = Tokens::get();
    let prefs = live_preferences(app);
    let zoom = format!("{} %", crate::drawing_sheet_page::zoom_percent(app, ctx));
    let label_width = |slot: &Slot| {
        if slot.id == LINE_WIDTH {
            return 0.0;
        }
        let label = if slot.id == SHEET_ZOOM { &zoom } else { slot_text(app, slot) };
        ctx.fonts_mut(|fonts| fonts.layout_no_wrap(label.to_owned(), crate::ui_kit::type_face::medium(ui_kit::NAV_TEXT), t.form_ink).size().x)
    };
    let (caps, own_pick) = (canvas_caps(app), own_pick(app));
    let has_sheet = crate::drawing_workspace::active(app) && crate::drawing_sheet_page::active_sheet(app).is_some();
    let shown = |slot: &Slot| shows(slot, caps, own_pick) && (!sheet_only(slot) || has_sheet);
    let mut bar = measure(content, &prefs, shown, label_width);
    let Some(_) = app.universal_panel_frame() else {
        return bar;
    };
    if !bar.rect.is_positive() {
        return bar;
    }
    let Ok(region) = crate::viewport::control_region(app, content) else {
        bar.rect = Rect::NOTHING;
        bar.slots.clear();
        bar.more = Rect::NOTHING;
        return bar;
    };
    let preferred = bar.rect.center();
    let place = |bar: &BarLayout| {
        region.place_footprint(
            solidcraft_engine::panels::Size { width: bar.rect.width(), height: bar.rect.height() },
            solidcraft_engine::panels::Point { x: preferred.x, y: preferred.y },
            t.space_4,
        )
    };
    let mut location = place(&bar);
    if location.is_none() {
        // Keep the existing value/label/More policy when a full row cannot fit.
        // Measure a smaller row, then validate its complete footprint against
        // the contour rather than anchoring it to a fictitious central strip.
        let width = region
            .free
            .iter()
            .filter(|bounds| bounds.size.height >= bar.rect.height() + 2.0 * t.space_4)
            .map(|bounds| (bounds.size.width - 2.0 * t.space_4).max(0.0))
            .max_by(f32::total_cmp)
            .unwrap_or(0.0);
        bar = measure(Rect::from_min_size(content.min, vec2(width, content.height())), &prefs, shown, label_width);
        if bar.rect.is_positive() {
            location = place(&bar);
        }
    }
    if location.is_none() {
        // A minimal More row may span adjacent sweep slabs even when no single
        // free piece is tall enough. Validate that measured footprint directly.
        let metrics = ui_kit::NavigationMetrics::for_size(app.preferences.navigation_bar.size);
        let width = metrics.button + 2.0 * (ui_kit::NAV_BORDER + ui_kit::NAV_PADDING + ui_kit::NAV_EDGE);
        bar = measure(Rect::from_min_size(content.min, vec2(width, content.height())), &prefs, shown, label_width);
        if bar.rect.is_positive() {
            location = place(&bar);
        }
    }
    if let Some(location) = location {
        let delta = crate::panel_runtime::egui_rect(location).min - bar.rect.min;
        bar.rect = bar.rect.translate(delta);
        for (_, rect) in &mut bar.slots {
            *rect = rect.translate(delta);
        }
        if bar.more.is_positive() {
            bar.more = bar.more.translate(delta);
        }
    } else {
        bar.rect = Rect::NOTHING;
        bar.slots.clear();
        bar.more = Rect::NOTHING;
    }
    bar
}

/// The slot's hover text: a hidden slot's reason, the setting a menu holds, the sketch's lock, or its name.
fn tip(app: &SolveApp, slot: &Slot, hidden: Option<&str>, key: bool) -> String {
    if let Some(hidden) = hidden {
        app.tr_by_id(hidden).to_owned()
    } else if let Some(value) = current_value(app, slot) {
        tr!("navbar.value_tip", name = app.tr_by_id(slot.label), value = value)
    } else if slot.id == ISOLATE && isolating(app) {
        tr!(app, "navbar.unisolate").to_owned()
    } else if slot.id == "projection" && projection_locked(app) {
        tr!(app, "nav.perspective.sketch").to_owned()
    } else if slot.id == LINE_WIDTH {
        if crate::drawing_sheet_page::line_width_is_ideal(app) {
            tr!(app, "navbar.line_width.to_paper").to_owned()
        } else {
            tr!(app, "navbar.line_width.to_ideal").to_owned()
        }
    } else if slot.id == "zoom" && key {
        tr!(app, "navbar.zoom_hold_tip").to_owned()
    } else {
        app.tr_by_id(slot.label).to_owned()
    }
}

/// Slot `slot`, at `index` of the stored list, as the bar component draws it.
fn preview_slot(app: &SolveApp, bar: &BarLayout, slot: &'static Slot, index: usize, rect: Rect, editing: (NavCaps, bool)) -> SlotView<'static> {
    // The editor's Render preview picks through Render's own filter, as Render does;
    // a slot the bar shows only on a drawing sheet is dimmed in both previews.
    let (caps, render) = editing;
    let hidden = (!shows(slot, caps, render) || sheet_only(slot)).then_some(if render {
        "navbar.custom.hidden_render"
    } else {
        "navbar.custom.hidden_design"
    });
    let key = slot.command.and_then(|id| crate::keymap::display_for(app, id));
    let value = slot.kind == NavigationKind::Menu && app.preferences.navigation_bar.menu_display(slot.id) == MenuDisplay::IconAndValue;
    SlotView {
        index,
        id: slot.id,
        kind: slot.kind,
        // While isolating, the icon of what a click does: all four circles filled.
        icon: slot_icon(app, slot),
        text: slot_text(app, slot).to_owned(),
        name: app.tr_by_id(slot.label).to_owned(),
        tip: tip(app, slot, hidden, key.is_some()),
        key,
        selected: false,
        enabled: true,
        hidden: hidden.is_some(),
        // A strong slot is its icon alone, labels or not (`Catalogue::strong`).
        show_text: if slot.id == LINE_WIDTH {
            false
        } else if slot.kind == NavigationKind::Menu {
            bar.values && value
        } else {
            bar.labels && !navigation_bar::strong(slot.id)
        },
        rect,
        // The View menu's slot, by the name older scenarios use.
        alias: (slot.id == "display").then_some("nav:view"),
        dot: false,
        context: Vec::new(),
    }
}

/// The measured row's slots, each with its index in the stored list (a slot the list no longer
/// holds is left out).
fn preview_slots(app: &SolveApp, bar: &BarLayout, editing: (NavCaps, bool)) -> Vec<SlotView<'static>> {
    let mut cursor = 0;
    let mut views = Vec::new();
    for (slot, rect) in &bar.slots {
        let Some((index, _)) = app.preferences.navigation_bar.slots.iter().enumerate().skip(cursor).find(|(_, id)| id.as_str() == slot.id) else {
            continue;
        };
        cursor = index + 1;
        views.push(preview_slot(app, bar, slot, index, *rect, editing));
    }
    views
}

pub(crate) fn show(app: &mut SolveApp, ui: &mut egui::Ui, rect: Rect) {
    if !app.ui.show_navigation_bar {
        return;
    }
    let Some(layout) = app.viewport.layout.as_ref().filter(|l| l.navigation.is_positive()) else { return };
    let measured = measured(app, ui.ctx(), layout.content);
    if !measured.rect.is_positive() {
        return;
    }
    crate::canvas::note_nav_bar(ui.ctx(), measured.rect);
    let dragging = ui.ctx().dragged_id().is_some() || ui.ctx().drag_stopped_id().is_some();
    let active = (!dragging && ui.rect_contains_pointer(crate::viewport::axis_rect(app, rect)))
        || app.viewport.axis_drag.is_some()
        || app.viewport.primary_nav.is_some()
        || app.viewport.orbit_from.is_some()
        || (app.viewport.mouse.is_some() && ui.input(|i| i.pointer.middle_down()))
        || app.viewport.modifier_nav.is_some()
        || app.viewport.spin;
    let Some(module) = app.navigation_placement(ui.ctx()) else { return };
    let root = &module.root;
    let requested = app.take_navigation_menu();
    let prefs = &app.preferences.navigation_bar;
    let (slots, overflow) = live_views(app, root, &measured);
    let bar = Bar {
        rect: measured.rect,
        size: prefs.size,
        edge: prefs.edge,
        idle: prefs.idle,
        active,
        slots,
        overflow,
        more: measured.more,
        labels: BarLabels {
            more: tr!(app, "navbar.more").to_owned(),
            customise: tr!(app, "navbar.custom.customise").to_owned(),
            hide: tr!(app, "navbar.custom.hide").to_owned(),
            reset: tr!(app, "navbar.custom.reset").to_owned(),
            remove: tr!(app, "navbar.custom.remove_bar").to_owned(),
        },
    };
    let mut opened = None;
    let action = nav_bar::show_requested(
        ui,
        &bar,
        requested.as_deref(),
        |id| if id == SELECTION_MODE { selection_menu(app) } else { presenter::child(root, id).map(presenter::menu).unwrap_or_default() },
        |id| opened = Some(id.to_owned()),
    );
    if let Some(target) = opened.as_deref().and_then(|id| presenter::child(root, id)) {
        post(app, ui.ctx(), &module, target, Act::Activate);
        app.navigation_menu_opened(presenter::key(target));
    }
    if let Some(action) = action {
        dispatch(app, ui.ctx(), &module, action);
        ui.ctx().request_repaint();
    }
}

fn live_views<'a>(app: &SolveApp, root: &'a Node, measured: &BarLayout) -> (Vec<SlotView<'a>>, Vec<SlotView<'a>>) {
    let prefs = &app.preferences.navigation_bar;
    // Only separators can repeat. The row contains the first separators, followed by those in More.
    let mut separators = prefs.slots.iter().enumerate().filter(|(_, key)| key.as_str() == "separator").map(|(i, _)| i);
    let mut placed = |slot: &'static Slot, rect| {
        let index = if slot.id == "separator" { separators.next() } else { prefs.slots.iter().position(|key| key == slot.id) };
        live_slot(app, root, measured, slot, index.unwrap_or(usize::MAX), rect)
    };
    let slots = measured.slots.iter().filter_map(|(slot, rect)| placed(slot, *rect)).collect();
    let overflow = measured.overflow.iter().filter_map(|slot| placed(slot, Rect::NOTHING)).collect();

    (slots, overflow)
}

fn slot_key(prefs: &crate::navigation_bar::NavigationBar, id: &str, index: usize) -> String {
    if id == "separator" {
        let ordinal = prefs.slots.iter().take(index.saturating_add(1)).filter(|key| key.as_str() == id).count();
        format!("separator:{ordinal}")
    } else {
        id.to_owned()
    }
}

fn live_slot<'a>(app: &SolveApp, root: &'a Node, bar: &BarLayout, slot: &'static Slot, index: usize, rect: Rect) -> Option<SlotView<'a>> {
    let prefs = &app.preferences.navigation_bar;
    let node = presenter::child(root, &slot_key(prefs, slot.id, index))?;
    let is_menu = slot.kind == NavigationKind::Menu;
    let mut view = SlotView {
        id: slot.id,
        kind: slot.kind,
        index,
        rect,
        alias: (slot.id == "display").then_some("nav:view"),
        icon: "",
        name: String::new(),
        text: String::new(),
        tip: String::new(),
        selected: false,
        enabled: true,
        hidden: false,
        key: if is_menu { slot.command.and_then(|id| crate::keymap::display_for(app, id)) } else { None },
        show_text: if slot.id == LINE_WIDTH {
            false
        } else if is_menu {
            bar.values && prefs.menu_display(slot.id) == MenuDisplay::IconAndValue
        } else {
            bar.labels && !navigation_bar::strong(slot.id)
        },
        dot: slot.id == SELECTION_MODE && crate::selection_mode::filters_off(app) > 0,
        context: Vec::new(),
    };
    presenter::slot(&mut view, node);
    if slot.id == ISOLATE
        && let Some(menu) = presenter::child(root, "context").and_then(|context| presenter::child(context, ISOLATE))
    {
        view.context = presenter::entries(menu);
    }
    if slot.id == "separator" {
        view.name = app.tr_by_id(slot.label).to_owned();
        view.tip.clone_from(&view.name);
    }
    Some(view)
}

fn post(app: &mut SolveApp, ctx: &egui::Context, module: &Described, node: &Node, act: Act) {
    app.dispatch_placed_intent(ctx, module, Intent { node: node.id.clone(), instance: module.instance.clone(), act, phase: Phase::Commit }, None);
}

fn dispatch(app: &mut SolveApp, ctx: &egui::Context, module: &Described, action: NavAction) {
    let root = &module.root;
    let context = presenter::child(root, "context");
    let mut act = Act::Activate;
    let target = match action {
        NavAction::Slot(id) => presenter::child(root, &id),
        NavAction::Context(item) => {
            let key = match item {
                ContextItem::Customise => "customise".into(),
                ContextItem::Hide => "hide".into(),
                ContextItem::Reset => "reset".into(),
                ContextItem::Remove(index) => {
                    let prefs = &app.preferences.navigation_bar;
                    let Some(id) = prefs.slots.get(index) else { return };
                    format!("remove:{}", slot_key(prefs, id, index))
                }
            };
            context.and_then(|c| presenter::child(c, &key))
        }
        // A selection-menu row belongs to the selection filter module.
        NavAction::Activate(activation) => {
            activation.post(&app.ui_runtime.post());
            return;
        }
        NavAction::Item { menu, item } => {
            let menu = if menu == ISOLATE { context.and_then(|c| presenter::child(c, ISOLATE)) } else { presenter::child(root, &menu) };
            menu.and_then(|node| presenter::choice(node, &item))
        }
        NavAction::Percent { menu, tenths } => {
            act = Act::Set(ValueData::Number(f64::from(tenths) / 10.0));
            presenter::child(root, &menu).and_then(|node| presenter::child(node, "percent"))
        }
    };
    if let Some(node) = target {
        if let NodeKind::Value(ValueNode { value: ValueData::Bool(on), .. }) = &node.kind {
            act = Act::Set(ValueData::Bool(!on));
        }
        post(app, ctx, module, node, act);
    }
}

pub(crate) fn current_style(app: &SolveApp) -> &str {
    app.tr_by_id(match app.ui.visual_style {
        1 => "navbar.style.shaded",
        2 => "navbar.style.wireframe",
        3 => "navbar.style.shaded_with_hidden_edges",
        4 => "navbar.style.shaded_with_sharp_edges",
        5 => "navbar.style.shaded_with_faint_tangents",
        _ => "navbar.style.shaded_with_edges",
    })
}

/// The setting a menu slot holds, for its button and tooltip; `None` for slots without one.
fn current_value<'a>(app: &'a SolveApp, slot: &Slot) -> Option<&'a str> {
    match slot.id {
        "visual_style" => Some(current_style(app)),
        "selection_mode" => Some(app.tr_by_id(crate::selection_mode::label_id(app.ui.pick_mode))),
        crate::navigation_slots::DRAG_SCOPE => Some(app.tr_by_id(crate::drag_scope::label_id(app.ui.drag_scope))),
        SHEET_ZOOM => Some("100 %"),
        _ => None,
    }
}

/// Whether the bar shows `slot` only on a drawing sheet.
fn sheet_only(slot: &Slot) -> bool {
    slot.id == SHEET_ZOOM || slot.id == LINE_WIDTH
}

/// Whether `slot` is a value menu whose Preferences inspector offers "Icon and value" / "Icon only".
pub(crate) fn has_value_display(slot: &Slot) -> bool {
    !slot.value_icons.is_empty() || slot.id == SHEET_ZOOM
}

pub(crate) fn slot_text<'a>(app: &'a SolveApp, slot: &Slot) -> &'a str {
    if slot.id == LINE_WIDTH {
        return app.tr_by_id(if crate::drawing_sheet_page::line_width_is_ideal(app) { "navbar.line_width.ideal" } else { "navbar.line_width.paper" });
    }
    match current_value(app, slot) {
        Some(value) if app.preferences.navigation_bar.menu_display(slot.id) == MenuDisplay::IconAndValue => value,
        _ => app.tr_by_id(slot.label),
    }
}

/// Both viewport and Preferences call this painter. Editing changes interaction and outlines only.
pub(crate) fn paint_row(
    app: &SolveApp,
    ui: &mut egui::Ui,
    bar: &BarLayout,
    open: &str,
    editing: Option<(Option<usize>, NavCaps, bool)>,
) -> Vec<(usize, &'static Slot, egui::Response)> {
    let snapshot;
    let mut views = if let Some((_, caps, render)) = editing {
        preview_slots(app, bar, (caps, render))
    } else {
        let Some(module) = app.ui_runtime.placement(app, "navigation", None) else { return Vec::new() };
        snapshot = module;
        live_views(app, &snapshot.root, bar).0
    };
    for view in &mut views {
        view.selected |= editing.is_none() && open == view.id;
    }
    // The settings' preview keeps its tips above, wherever the bar sits in the view.
    let edge = if editing.is_some() { NavigationEdge::Bottom } else { app.preferences.navigation_bar.edge };
    let responses = nav_bar::paint_slots(ui, bar.rect, app.preferences.navigation_bar.size, edge, &views, editing.map(|(selected, _, _)| selected));
    views.iter().zip(responses).filter_map(|(view, response)| Some((view.index, navigation_bar::find(view.id)?, response))).collect()
}

/// "What a click picks": the selection filter module's modes, then its pick filters.
fn selection_menu(app: &SolveApp) -> nav_bar::Menu {
    nav_bar::Menu { entries: app.selection_filter_rows(ui_kit::present::selection_filter::Placement::Navigation), close_on_pick: true }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::view_navigation::{ViewNavigation, set_projection};
    use crate::navigation_bar::*;
    use crate::navigation_slots::CATALOGUE;
    use crate::ui_intent::Module;
    use serde_json::json;

    /// #24826: Add mode is a row of the bar's selection menu, beside the modes it changes: two
    /// clicks switch it, with no Preferences visit, and the row shows the setting.
    #[test]
    fn the_selection_menu_switches_add_mode() {
        let mut h = crate::scenario::Harness::new();
        h.frames(2);
        let row = |app: &SolveApp| selection_menu(app).entries.into_iter().find(|item| item.id == "click_adds").and_then(|item| item.checked);
        assert_eq!(row(&h.app), Some(false), "off by default, shown unchecked");
        for on in [true, false] {
            h.step(&json!({"click": {"handle": "nav:slot:selection_mode"}})).unwrap();
            h.step(&json!({"click": {"handle": "nav:selection:click_adds"}})).unwrap();
            h.frames(2);
            assert_eq!(h.app.preferences.selection_click_adds, on);
            assert_eq!(row(&h.app), Some(on));
        }
    }

    /// #29725 review: an open sketch hides the selection menu while Add mode still decides what a
    /// click there does, so the command (command search, or a key) switches it and says so; the
    /// sketch, its picks and the undo steps stay as they were.
    #[test]
    fn add_mode_switches_during_a_sketch() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [30, 0], [30, 20]]})).unwrap();
        h.frames(2);
        assert!(crate::scenario::rect_of("nav:slot:selection_mode").is_none(), "a sketch hides the selection menu");
        let before = (h.app.session.active_sketch, h.app.session.undo.len(), h.app.session.doc.to_json());
        for on in [true, false] {
            h.call("ui.start", json!({"command": "select.click_adds"}));
            h.frames(2);
            assert_eq!(h.app.preferences.selection_click_adds, on);
            let status = h.app.status.as_ref().map(|(text, _, error)| (text.clone(), *error));
            let text = if on { "A plain click adds to the selection (Esc clears it)" } else { "A plain click replaces the selection" };
            assert_eq!(status, Some((text.to_owned(), false)));
            assert_eq!((h.app.session.active_sketch, h.app.session.undo.len(), h.app.session.doc.to_json()), before, "{on}");
        }
    }

    #[test]
    fn default_slots_and_canvas_availability_preserve_navigation() {
        crate::navigation_slots::install();
        let bar = NavigationBar::default();
        assert_eq!(
            bar.slots,
            ["orbit", "pan", "zoom", "separator", "fit", "look_at", "home", "separator", "selection_mode", "visual_style", "display"]
        );
        let flat = NavCaps { orbit: false, pick: false };
        for caps in [NavCaps::MODEL, NavCaps::RENDER, flat] {
            let shown: Vec<_> = CATALOGUE.iter().filter(|slot| slot.available(caps.orbit, caps.pick)).map(|slot| slot.id).collect();
            for id in ["orbit", "spin", "look_at", "projection", "visual_style"] {
                assert_eq!(shown.contains(&id), caps.orbit && (caps.pick || !matches!(id, "look_at" | "visual_style")), "{caps:?}: {id}");
            }
            for id in ["pan", "zoom", "fit", "home", "display", "grid", "ground_shadow", "ambient_occlusion"] {
                assert!(shown.contains(&id), "{caps:?}: {id}");
            }
            // The selection mode only where a click picks from the model, by no rule of the page's own.
            let selection = find("selection_mode").unwrap();
            assert_eq!(shows(selection, caps, false), caps.pick, "{caps:?}");
            assert!(!shows(selection, caps, true), "{caps:?}: an open sketch or Render");
        }
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let caps = canvas_caps(&app);
        assert!(find("visual_style").unwrap().available(caps.orbit, caps.pick), "the previous bar kept style available in a sketch");
        assert!(!shows(find("selection_mode").unwrap(), caps, own_pick(&app)), "a sketch picks its own geometry");
    }

    /// The bar editor's Render preview dims the selection mode and says why, as Render's own bar
    /// leaves it out; the model's preview shows it.
    #[test]
    fn the_editors_render_preview_dims_the_selection_mode() {
        crate::navigation_slots::install();
        let app = crate::SolveApp::new(Default::default(), Default::default());
        let content = Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 200.0));
        let bar = measure(content, &app.preferences.navigation_bar, |slot| NavCaps::MODEL.shows(slot), |_| 0.0);
        for render in [false, true] {
            let caps = if render { NavCaps::RENDER } else { NavCaps::MODEL };
            let view = preview_slots(&app, &bar, (caps, render)).into_iter().find(|view| view.id == "selection_mode").unwrap();
            assert_eq!(view.hidden, render);
            assert_eq!(view.tip, if render { tr!(app, "navbar.custom.hidden_render") } else { "Selection mode · Faces & edges" }, "{render}");
        }
    }

    /// `sheet_zoom` only appears on a drawing sheet, so both Design and Render previews dim it
    /// with the matching hover reason, show the compact `"100 %"` value instead of its full
    /// catalogue label, and respect `IconOnly` when chosen in the inspector.
    #[test]
    fn the_editors_preview_dims_sheet_zoom_and_uses_compact_percent_value() {
        crate::navigation_slots::install();
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.preferences.navigation_bar.slots.extend([SHEET_ZOOM.into(), LINE_WIDTH.into()]);
        let slot = find(SHEET_ZOOM).unwrap();
        assert!(has_value_display(slot));
        assert!(!has_value_display(find("display").unwrap()));
        assert_eq!(slot_text(&app, slot), "100 %");

        let content = Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 200.0));
        let bar = measure(content, &app.preferences.navigation_bar, |slot| NavCaps::MODEL.shows(slot), |_| 0.0);
        for render in [false, true] {
            let caps = if render { NavCaps::RENDER } else { NavCaps::MODEL };
            let view = preview_slots(&app, &bar, (caps, render)).into_iter().find(|view| view.id == SHEET_ZOOM).unwrap();
            assert!(view.hidden, "sheet_zoom is hidden in Design and Render previews (render={render})");
            assert_eq!(view.tip, if render { tr!(app, "navbar.custom.hidden_render") } else { tr!(app, "navbar.custom.hidden_design") }, "{render}");
            assert_eq!(view.text, "100 %");
            assert!(view.show_text, "value menu shows its compact value by default");
            let line_width = preview_slots(&app, &bar, (caps, render)).into_iter().find(|view| view.id == LINE_WIDTH).unwrap();
            assert!(line_width.hidden, "the line-width switch is shown only on a sheet too (render={render})");
            assert_eq!(line_width.tip, view.tip, "{render}");
        }

        app.preferences.navigation_bar.slot_options.insert(SHEET_ZOOM.into(), SlotOptions { shows: MenuDisplay::IconOnly });
        let bar_icon = measure(content, &app.preferences.navigation_bar, |slot| NavCaps::MODEL.shows(slot), |_| 0.0);
        let view_icon = preview_slots(&app, &bar_icon, (NavCaps::MODEL, false)).into_iter().find(|view| view.id == SHEET_ZOOM).unwrap();
        assert!(!view_icon.show_text, "IconOnly hides the value text in the preview");
    }

    #[test]
    fn projection_lock_belongs_only_to_the_sketching_view() {
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let owner = app.session.sketching_view.unwrap();
        let sketch = app.session.active_sketch;
        let other = app.docs.views.open(solidcraft_views::ViewKind::Model, None, false);
        app.docs.views.activate(owner);
        assert!(projection_locked(&app));
        app.viewport.compass_view = Some(other);
        assert!(!projection_locked(&app), "another view keeps its own projection control");
        set_projection(&mut app, true);
        assert!(app.ui.perspective);
        assert_eq!(app.session.active_sketch, sketch);
        app.viewport.compass_view = Some(owner);
        assert!(projection_locked(&app), "the owning card retains sketch projection");
    }

    /// Display -> Show -> Grid reflects and toggles only the sketching view's open sketch grid,
    /// leaving the viewport's Grid switch and other views untouched (#28838).
    #[test]
    fn display_menu_grid_toggles_only_the_sketching_views_sketch_grid() {
        crate::navigation_slots::install();
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.ui.show_grid = false;
        app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let owner = app.session.sketching_view.unwrap();
        let other = app.docs.views.open(solidcraft_views::ViewKind::Model, None, false);
        app.docs.views.activate(owner);
        let module = ViewNavigation::new().unwrap();
        let grid = |app: &SolveApp| {
            let root = module.describe(app);
            presenter::child(presenter::child(&root, "display").unwrap(), "grid").unwrap().clone()
        };
        let grid_checked = |app: &SolveApp| match grid(app).kind {
            crate::ui_intent::NodeKind::Action(a) => a.checked,
            _ => None,
        };
        let toggle_grid = |app: &mut SolveApp| {
            let mut module = ViewNavigation::new().unwrap();
            let intent = Intent { node: grid(app).id, instance: module.instance(), act: Act::Activate, phase: Phase::Commit };
            module.handle(app, intent);
        };

        app.viewport.compass_view = Some(owner);
        assert_eq!(grid_checked(&app), Some(true), "an open sketch shows its grid even when the 3D grid switch is off");
        toggle_grid(&mut app);
        assert!(crate::viewport::active_view(&app).hide_grid);
        assert_eq!(grid_checked(&app), Some(false));
        assert!(!app.ui.show_grid, "the viewport's Grid switch stays untouched");

        app.viewport.compass_view = Some(other);
        assert_eq!(grid_checked(&app), Some(false), "another view reflects the viewport's Grid switch");
        toggle_grid(&mut app);
        assert!(app.ui.show_grid);
        assert_eq!(grid_checked(&app), Some(true));

        app.viewport.compass_view = Some(owner);
        assert!(crate::viewport::active_view(&app).hide_grid, "the other view's toggle leaves the sketch grid hidden");
        assert_eq!(grid_checked(&app), Some(false));
        toggle_grid(&mut app);
        assert!(!crate::viewport::active_view(&app).hide_grid);
        assert_eq!(grid_checked(&app), Some(true));
        assert!(app.ui.show_grid);
    }

    #[test]
    fn navigation_preview_and_viewport_share_the_row_painter() {
        let ctx = crate::fonts::test_context();
        let app = crate::SolveApp::new(Default::default(), Default::default());
        let content = Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 200.0));
        let bar = measure(content, &app.preferences.navigation_bar, |slot| NavCaps::MODEL.shows(slot), |_| 0.0);
        let paint = |editing| {
            crate::test_support::frame(&ctx, egui::RawInput::default(), |ui| {
                crate::navigation_bar_view::paint_row(&app, ui, &bar, "", editing);
            })
        };
        let live = paint(None);
        let preview = paint(Some((None, NavCaps::MODEL, false)));
        assert_eq!(live.shapes.len(), preview.shapes.len());
        for (live, preview) in live.shapes.iter().zip(&preview.shapes) {
            assert_eq!(live.clip_rect, preview.clip_rect);
            if let (egui::Shape::Rect(live), egui::Shape::Rect(preview)) = (&live.shape, &preview.shape)
                && live.fill != preview.fill
            {
                assert_eq!(live.fill, solidcraft_theme::Tokens::get().dialog_body.gamma_multiply(0.97));
                assert_eq!(preview.fill, solidcraft_theme::Tokens::get().dialog_body);
                let mut opaque = live.clone();
                opaque.fill = preview.fill;
                assert_eq!(&opaque, preview, "only the board's opaque editing surface differs");
            } else if live.shape != preview.shape {
                // A menu's artwork and value text (the selection mode shows its value by default).
                let (from, to) = (live.shape.visual_bounding_rect(), preview.shape.visual_bounding_rect());
                assert!(bar.slots.iter().any(|(slot, rect)| slot.kind == NavigationKind::Menu && rect.contains(from.center())));
                let delta = to.min - from.min;
                assert_eq!(delta.y, 0.0);
                assert_eq!(delta.x.abs(), crate::ui_kit::NAV_BORDER, "editing menus include their CSS transparent border");
                let mut shifted = live.shape.clone();
                shifted.translate(delta);
                assert_eq!(shifted, preview.shape, "menu padding changes no artwork, text, colour, UVs or other geometry");
            } else {
                assert_eq!(live, preview, "slot painting is identical in both callers");
            }
        }
    }

    #[test]
    fn navigation_profile_export_import_preserves_menu_options_and_legacy_profiles() {
        let mut source = crate::SolveApp::new(Default::default(), Default::default());
        source.preferences.navigation_bar.slots = vec!["visual_style".into()];
        source.preferences.navigation_bar.slot_options.insert("visual_style".into(), SlotOptions { shows: MenuDisplay::IconAndValue });
        let profile = crate::toolbar_custom::export(&source);
        let mut dest = crate::SolveApp::new(Default::default(), Default::default());
        crate::toolbar_custom::import(&mut dest, &profile).unwrap();
        assert_eq!(source.preferences.navigation_bar, dest.preferences.navigation_bar);
        let before = dest.preferences.navigation_bar.clone();
        crate::toolbar_custom::import(&mut dest, &json!({"format":"solidcraft-shortcuts/1"})).unwrap();
        assert_eq!(before, dest.preferences.navigation_bar);
    }

    #[test]
    fn navigation_context_menus_customise_hide_reset_and_remove() {
        for action in ["customise", "hide", "reset", "remove"] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.navigation_bar.slots = vec!["pan".into(), "fit".into()];
            h.frames(4);
            if action == "remove" {
                h.step(&json!({"click":{"handle":"nav:slot:pan"},"button":"right"})).unwrap();
            } else {
                let bar = crate::scenario::rect_of("nav:outer").unwrap();
                h.step(&json!({"click":[bar.left()+1.0,bar.top()+1.0],"button":"right"})).unwrap();
            }
            h.frames(3);
            for entry in ["customise", "hide", "reset", "remove"] {
                assert_eq!(
                    crate::scenario::handle_at(&format!("nav:context:{entry}")).is_some(),
                    if action == "remove" { entry == "remove" } else { entry != "remove" },
                    "{entry} follows the board's bar/slot split"
                );
            }
            crate::test_support::click(&mut h, &format!("nav:context:{action}"));
            match action {
                "customise" => {
                    assert!(h.app.prefs_window.shell.open);
                    assert_eq!(h.app.prefs_window.shell.section, crate::prefs::PAGE_LAYOUT);
                    assert!(crate::scenario::rect_of("prefs:navbar:preview").is_some());
                }
                "hide" => assert!(!h.app.ui.show_navigation_bar),
                "reset" => assert_eq!(h.app.preferences.navigation_bar, NavigationBar::default()),
                _ => assert_eq!(h.app.preferences.navigation_bar.slots, ["fit"]),
            }
        }
    }

    #[test]
    fn the_view_menu_slot_is_named_nav_view_on_the_bar_and_in_more() {
        let mut h = crate::scenario::Harness::new();
        h.app.ui.show_browser = false;
        h.app.ui.show_timeline = false;
        h.call("ui.prefs", json!({"navigation_bar":{"slots":["display","fit","home"]}}));
        h.settle();
        let on_bar = solidcraft_ui_registry::handle_at("nav:slot:display").expect("the View slot is on the bar");
        assert_eq!(solidcraft_ui_registry::handle_at("nav:view"), Some(on_bar));
        // Many slots before it in a narrow view fold the View slot into More.
        h.call(
            "ui.prefs",
            json!({"navigation_bar":{"slots":["pan","fit","home","visual_style","grid","ground_shadow","ambient_occlusion","projection","spin","orbit","zoom","display"]}}),
        );
        h.call("ui.resize", json!({"width":300,"height":600}));
        h.settle();
        assert!(solidcraft_ui_registry::handle_at("nav:slot:display").is_none() && solidcraft_ui_registry::handle_at("nav:view").is_none(), "folded");
        h.step(&json!({"click":{"handle":"nav:more"}})).unwrap();
        let in_more = solidcraft_ui_registry::handle_at("nav:slot:display").expect("More lists the View slot");
        assert_eq!(solidcraft_ui_registry::handle_at("nav:view"), Some(in_more));
    }

    /// #8120: Isolate is a slot the user adds, never on a new bar and never added by itself. On
    /// the bar it is greyed out with nothing selected, isolates the selection, then shows on in the
    /// strong fill with Unisolate's icon (alone, labels or not), and a second click brings the
    /// rest back.
    #[test]
    fn the_isolate_slot_isolates_and_unisolates() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0]})).unwrap();
        let kept = h.app.session.model.state().bodies[0].name.clone();
        h.app.run("browser.visibility", json!({"items": [kept.clone()], "visible": true, "isolate": true})).unwrap();
        h.settle();
        assert!(!h.app.preferences.navigation_bar.slots.iter().any(|id| id == ISOLATE), "not on a new bar");
        assert!(solidcraft_ui_registry::handle_at("nav:slot:isolate").is_none(), "never added by itself");
        h.app.run("browser.unisolate", json!({})).unwrap();
        h.app.preferences.navigation_bar.slots.push(ISOLATE.into());
        h.app.run("select.set", json!({"items": []})).unwrap();
        h.settle();
        fn view<'a>(h: &crate::scenario::Harness, root: &'a Node) -> SlotView<'a> {
            let slot = find(ISOLATE).expect("the Isolate slot");
            let bar = measured(&h.app, &h.ctx, Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0)));
            live_slot(&h.app, root, &bar, slot, 0, Rect::NOTHING).unwrap()
        }
        let navigation = ViewNavigation::new().unwrap();
        let root = navigation.describe(&h.app);
        let idle = view(&h, &root);
        assert!(!idle.enabled && !idle.selected && idle.icon == ISOLATE, "greyed out with nothing selected");
        h.app.run("select.set", json!({"items": [{"type": "body", "name": kept}]})).unwrap();
        h.settle();
        assert!(view(&h, &navigation.describe(&h.app)).enabled);
        crate::test_support::click(&mut h, "nav:slot:isolate");
        h.settle();
        assert_eq!(h.app.session.visibility.hidden_bodies.len(), 1, "the other body is hidden");
        h.app.preferences.navigation_bar.labels = crate::navigation_bar::Labels::Labels;
        // Publish the labelled bar's new button rectangles before the next pointer click.
        h.frames(2);
        let root = navigation.describe(&h.app);
        let on = view(&h, &root);
        assert!(on.enabled && on.selected && on.icon == "unisolate" && !on.show_text, "on, Unisolate's icon alone");
        assert!(navigation_bar::strong(ISOLATE) && !navigation_bar::strong("grid"), "only Isolate takes the strong fill");
        // Its right-click rows choose how the view shows what an Isolate hid, the current marked.
        let rows: Vec<(&str, bool)> = on.context.iter().map(|item| (item.id.as_str(), item.checked == Some(true))).collect();
        assert_eq!(rows, [("hidden", true), ("transparent", false), ("wireframe", false)], "no click choice while hidden");
        let module = h.app.navigation_placement(&h.ctx).unwrap();
        dispatch(&mut h.app, &h.ctx, &module, NavAction::Item { menu: ISOLATE.into(), item: "wireframe".into() });
        assert_eq!(h.app.preferences.isolate_others, solidcraft_engine::schema::view_navigation::IsolateShow::Wireframe);
        let rows: Vec<(String, bool)> =
            view(&h, &navigation.describe(&h.app)).context.into_iter().map(|item| (item.id, item.checked == Some(true))).collect();
        let rows: Vec<(&str, bool)> = rows.iter().map(|(id, selected)| (id.as_str(), *selected)).collect();
        assert_eq!(rows, [("hidden", false), ("transparent", false), ("wireframe", true), ("pick:select", true), ("pick:through", false)]);
        let module = h.app.navigation_placement(&h.ctx).unwrap();
        dispatch(&mut h.app, &h.ctx, &module, NavAction::Item { menu: ISOLATE.into(), item: "pick:through".into() });
        assert!(!h.app.preferences.isolate_others_pick, "clicks go through");
        crate::test_support::click(&mut h, "nav:slot:isolate");
        h.settle();
        assert!(h.app.session.visibility.hidden_bodies.is_empty(), "every body is back");
        assert!(!view(&h, &navigation.describe(&h.app)).selected);
    }

    #[test]
    fn catalogue_slot_descriptions_explain_slots_without_settings_jargon() {
        crate::i18n::install();
        for slot in CATALOGUE {
            for language in ["en", "ja", "zh"] {
                let description = solidcraft_ui_text::Locale::for_language(language).text(slot.description);
                assert!(!description.trim().is_empty() && description != slot.description, "{language}: {} needs a description", slot.id);
                assert!(description.ends_with(['.', '。']), "{language}: {} must be a sentence", slot.id);
                let lower = description.to_lowercase();
                assert!(!lower.contains("icon only") && !lower.contains("icon and value"), "{language}: {} describes settings controls", slot.id);
                // The owner's exact Grid/Shadow copy uses "Shows" as a visibility verb,
                // rather than naming the inspector's Shows setting.
                let words = if language == "en" && matches!(slot.id, "grid" | "ground_shadow") {
                    description.strip_prefix("Shows or hides ").expect("the specified visibility description")
                } else {
                    description
                };
                assert!(
                    !words.split(|c: char| !c.is_alphabetic()).any(|word| word.eq_ignore_ascii_case("shows")),
                    "{language}: {} names the Shows setting",
                    slot.id
                );
            }
        }
        assert!(find("future_slot").is_none(), "unknown slots have no catalogue description");
    }

    /// On a drawing sheet the line-width switch is on the bar beside Home and one click changes
    /// the open sheet's mode. The model bar does not carry it. The mode is not a preference.
    #[test]
    fn the_line_width_switch_sits_beside_home_on_a_drawing_sheet() {
        crate::navigation_slots::install();
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1400, "height": 900}));
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        crate::drawing_workspace::enter(&mut h.app, true).unwrap();
        h.frames(4);
        assert!(!crate::drawing_sheet_page::line_width_is_ideal(&h.app));
        assert!((crate::drawing_sheet_page::line_width_scale_now(&h.app) - 1.0).abs() < 1e-9);
        let home = solidcraft_ui_registry::handle_at("nav:slot:home").expect("Home is on the bar");
        let width = solidcraft_ui_registry::handle_at("nav:slot:line_width").expect("the line-width switch is on the bar");
        assert!(width.x > home.x, "the switch sits to the right of Home: {width:?} {home:?}");
        crate::test_support::click(&mut h, "nav:slot:line_width");
        h.frames(2);
        assert!(crate::drawing_sheet_page::line_width_is_ideal(&h.app));
        crate::drawing_workspace::enter(&mut h.app, false).unwrap();
        h.frames(3);
        assert!(!crate::drawing_workspace::active(&h.app), "Design is showing");
        assert!(live_preferences(&h.app).slots.iter().all(|id| id != LINE_WIDTH), "the model bar does not gain the line-width switch");
    }
}
