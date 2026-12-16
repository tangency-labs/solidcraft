//! Measured single-row navigation bar. Commands own all view changes.
use crate::SolveApp;
pub(crate) use crate::modules::view_navigation::canvas_caps;
use crate::modules::view_navigation::{
    ISOLATE, SELECTION_MODE, SHEET_ZOOM, isolating, live_preferences, own_pick, projection_locked, shows, slot_icon,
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
        let label = if slot.id == SHEET_ZOOM { &zoom } else { slot_text(app, slot) };
        ctx.fonts_mut(|fonts| fonts.layout_no_wrap(label.to_owned(), crate::ui_kit::type_face::medium(ui_kit::NAV_TEXT), t.form_ink).size().x)
    };
    let (caps, own_pick) = (canvas_caps(app), own_pick(app));
    let has_sheet = crate::drawing_workspace::active(app) && crate::drawing_sheet_page::active_sheet(app).is_some();
    let shown = |slot: &Slot| shows(slot, caps, own_pick) && (slot.id != SHEET_ZOOM || has_sheet);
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
    } else if slot.id == "zoom" && key {
        tr!(app, "navbar.zoom_hold_tip").to_owned()
    } else {
        app.tr_by_id(slot.label).to_owned()
    }
}

/// Slot `slot`, at `index` of the stored list, as the bar component draws it.
fn preview_slot(app: &SolveApp, bar: &BarLayout, slot: &'static Slot, index: usize, rect: Rect, editing: (NavCaps, bool)) -> SlotView<'static> {
    // The editor's Render preview picks through Render's own filter, as Render does.
    let (caps, render) = editing;
    let hidden = (!shows(slot, caps, render)).then_some(if render { "navbar.custom.hidden_render" } else { "navbar.custom.hidden_design" });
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
        show_text: if slot.kind == NavigationKind::Menu { bar.values && value } else { bar.labels && !navigation_bar::strong(slot.id) },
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
        show_text: if is_menu {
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
        _ => "navbar.style.shaded_with_edges",
    })
}

/// The setting a menu slot holds, for its button and tooltip; `None` for slots without one.
fn current_value<'a>(app: &'a SolveApp, slot: &Slot) -> Option<&'a str> {
    match slot.id {
        "visual_style" => Some(current_style(app)),
        "selection_mode" => Some(app.tr_by_id(crate::selection_mode::label_id(app.ui.pick_mode))),
        crate::navigation_slots::DRAG_SCOPE => Some(app.tr_by_id(crate::drag_scope::label_id(app.ui.drag_scope))),
        _ => None,
    }
}

pub(crate) fn slot_text<'a>(app: &'a SolveApp, slot: &Slot) -> &'a str {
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

<<<<<<< HEAD
fn menu_row(id: impl Into<String>, label: impl Into<String>, icon: impl Into<String>, target: impl Into<String>) -> ui_kit::Item {
    let (id, label, icon, target) = (id.into(), label.into(), icon.into(), target.into());
    let mut item = ui_kit::Item::action(&id, &label, &icon);
    if !target.is_empty() {
        item.aliases.push(target);
    }
    item
}

/// The rows of the menu slot `id` opens (none for an unknown one, which closes it).
fn menu(app: &SolveApp, id: &str, zoom: f32) -> Menu {
    match id {
        SHEET_ZOOM => Menu {
            entries: vec![
                {
                    let mut item = menu_row("percent", tr!(app, "ui.sheet_page.zoom"), "", "sheet:zoom");
                    item.number = Some(ui_kit::MenuNumber { value: f64::from(zoom), min: 5.0, max: 3200.0, speed: 1.0, suffix: " %".into() });
                    item.keep_open = true;
                    item
                },
                menu_row("actual", tr!(app, "ui.sheet_page.actual_size"), "zoom", "sheet:actual_size"),
                menu_row("fit", tr!(app, "ui.sheet_page.fit"), "fit", "sheet:fit"),
            ],
            close_on_pick: true,
        },
        SELECTION_MODE => selection_menu(app),
        "visual_style" => style_menu(app),
        "display" => display_menu(app),
        _ => Menu::default(),
    }
}

/// "What a click picks": the five modes that pick from the model, then sketch geometry. A pick
/// runs `select.mode` and closes the menu.
fn selection_menu(app: &SolveApp) -> Menu {
    use solidcraft_engine::PickMode;
    let mut entries = vec![ui_kit::Item::heading(tr!(app, "navbar.selection.heading"))];
    for (mode, icon) in crate::navigation_slots::selection_mode_icons() {
        if mode == PickMode::Sketch {
            entries.push(ui_kit::Item::sep());
        }
        let id = crate::selection_mode::id(mode);
        let mut row = menu_row(&id, app.tr_by_id(crate::selection_mode::label_id(mode)), icon, format!("nav:selection:{id}"));
        row.selected = app.ui.pick_mode == mode;
        row.checked = Some(row.selected);
        row.radio = true;
        entries.push(row);
    }
    entries.extend([ui_kit::Item::sep(), pick_filters_row(app)]);
    Menu { entries, close_on_pick: true }
}

/// The detailed pick, one row deep: which kinds of object a click can take, and the drag shape.
/// Its flyout stays open, as several filters are often changed in one visit.
fn pick_filters_row(app: &SolveApp) -> ui_kit::Item {
    let off = crate::selection_mode::filters_off(app);
    let filter = |id: &str, label: &str, indent: bool| {
        let mut row = menu_row(format!("filter:{id}"), label, "", format!("nav:filter:{id}"));
        row.checked = Some(!app.ui.pick_off.iter().any(|x| x == id));
        row.indent = usize::from(indent);
        row
    };
    let mut entries = vec![ui_kit::Item::heading(tr!(app, "navbar.filters_solid"))];
    entries.extend(crate::selection_mode::SOLID_FILTERS.iter().map(|(id, label)| filter(id, solidcraft_ui_text::tr_label(label), false)));
    entries.extend([ui_kit::Item::sep(), ui_kit::Item::heading(tr!(app, "navbar.filters_sketch"))]);
    entries.extend(crate::selection_mode::SKETCH_FILTERS.iter().map(|(id, key, indent)| filter(id, app.tr_by_id(key), *indent)));
    entries.extend([
        ui_kit::Item::sep(),
        ui_kit::Item::heading(tr!(app, "navbar.filters_shape")),
        {
            let mut item = menu_row("shape:0", tr!(app, "navbar.shape_rectangle"), "", "nav:shape:rectangle");
            item.checked = Some(!app.ui.lasso_select);
            item.radio = true;
            item.keep_open = true;
            item
        },
        {
            let mut item = menu_row("shape:1", tr!(app, "navbar.shape_lasso"), "", "nav:shape:lasso");
            item.checked = Some(app.ui.lasso_select);
            item.radio = true;
            item.keep_open = true;
            item
        },
        ui_kit::Item::sep(),
        menu_row("filters_reset", tr!(app, "navbar.filters_reset"), "reset", "nav:filter:reset"),
    ]);
    let mut row = menu_row("pick_filters", tr!(app, "navbar.pick_filters"), "filter", "nav:selection:pick_filters");
    row.shortcut = if off > 0 { tr!("navbar.filters_off", count = &off.to_string()) } else { String::new() };
    row.children = entries;
    row.keep_open = true;
    row
}

/// Visual style: the four styles, then Translucent (later); a pick closes the menu.
fn style_menu(app: &SolveApp) -> Menu {
    let mut entries: Vec<ui_kit::Item> = crate::navigation_slots::VISUAL_STYLES
        .iter()
        .enumerate()
        .map(|(index, (style, _))| {
            let mut row = menu_row(
                *style,
                app.tr_by_id(&format!("navbar.style.{style}")),
                crate::navigation_slots::visual_style_icon(index as u8),
                format!("nav:style:{style}"),
            );
            row.selected = app.ui.visual_style == index as u8;
            row.checked = Some(row.selected);
            row.radio = true;
            row
        })
        .collect();
    entries.push(ui_kit::Item::sep());
    let mut later = menu_row("translucent", tr!(app, "navbar.translucent"), "style_translucent", "");
    later.enabled = false;
    later.shortcut = tr!(app, "navbar.later").to_owned();
    entries.push(later);
    Menu { entries, close_on_pick: true }
}

/// The View menu: graphics preset, what the view shows, projection, cursor and the assistant.
fn display_menu(app: &SolveApp) -> Menu {
    let row = |id: &str, label: &str, icon: &str, target: &str, selected: bool| {
        let mut row = menu_row(id, label, icon, target);
        row.selected = selected;
        row.checked = Some(selected);
        row
    };
    let mut entries = vec![ui_kit::Item::heading(tr!(app, "navbar.graphics"))];
    let current = crate::prefs::graphics_preset(&app.preferences);
    let mut preset = menu_row("preset", tr!(app, "navbar.preset"), "", "view:graphics_preset");
    preset.shortcut = app.tr_by_id(&format!("ui.graphics_{current}")).to_owned();
    preset.children = [("performance", "ui.graphics_performance"), ("quality", "ui.graphics_quality")]
        .into_iter()
        .map(|(id, label)| {
            let mut item = row(id, app.tr_by_id(label), "", &format!("view:graphics_preset:{id}"), current == id);
            item.radio = true;
            item
        })
        .collect();
    entries.extend([preset, ui_kit::Item::sep(), ui_kit::Item::heading(tr!(app, "navbar.show"))]);
    for id in ["grid", "ground_shadow", "ambient_occlusion"] {
        let Some(slot) = navigation_bar::find(id) else { continue };
        entries.push(row(
            slot.id,
            app.tr_by_id(slot.label),
            slot.current_icon(crate::navigation_slots::value(&app.ui, slot)),
            &format!("view:{id}"),
            selected(app, slot.id),
        ));
    }
    let mode = crate::prefs::ground_shadow_mode(app);
    let key = match mode {
        "off" => "ui.ground_shadow_off",
        "projected" => "ui.ground_shadow_projected",
        _ => "ui.ground_shadow_ellipse",
    };
    let mut style = menu_row("ground_shadow_style", tr!(app, "ui.ground_shadow_style"), "", "view:ground_shadow_style");
    style.shortcut = app.tr_by_id(key).to_owned();
    style.children = [("off", "ui.ground_shadow_off"), ("ellipse", "ui.ground_shadow_ellipse"), ("projected", "ui.ground_shadow_projected")]
        .into_iter()
        .map(|(value, label)| {
            let mut item = row(value, app.tr_by_id(label), "", &format!("view:ground_shadow:{value}"), mode == value);
            item.radio = true;
            item
        })
        .collect();
    entries.push(style);
    let mut axes = row(
        "origin_axes_across_view",
        tr!(app, "prefs.origin_axes_across_view"),
        "origin",
        "view:origin_axes_across_view",
        app.preferences.origin_axes_across_view,
    );
    axes.tip = Some(tr!(app, "prefs.origin_axes_across_view_help").to_owned());
    entries.push(axes);
    // The scale bar in the view's bottom left corner (#375).
    let mut scale_bar = row("scale_bar", tr!(app, "view.scale_bar"), "measure", "view:scale_bar_toggle", app.preferences.scale_bar);
    scale_bar.tip = Some(tr!(app, "view.scale_bar_help").to_owned());
    entries.push(scale_bar);
    // The Browser tree panel closes from its own host menu, which left no way back (#16058).
    let mut browser = row("browser_tree", tr!(app, "cmd.view_browser"), "list", "view:browser_tree", crate::browser::panel_open(app));
    browser.tip = Some(tr!(app, "help.view.browser").to_owned());
    entries.push(browser);
    // Manufacturing intent (#21070): every visible item that applies in the design's mode, drawn
    // over the model whatever tool is open.
    let mut intent = row("intent_shown", tr!(app, "ui.intent.show"), "select", "view:intent_shown", app.intent_shown.get());
    intent.tip = Some(tr!(app, "ui.intent.show_help").to_owned());
    entries.push(intent);
    // The History timeline bar closes from its own host menu too, so keep a toggle here (#25216).
    let mut timeline = row("timeline", tr!(app, "cmd.view_timeline"), "list", "view:timeline", crate::timeline::panel_open(app));
    timeline.tip = Some(tr!(app, "help.view.timeline").to_owned());
    entries.push(timeline);
    entries.extend([ui_kit::Item::sep(), ui_kit::Item::heading(tr!(app, "navbar.projection_heading"))]);
    for (perspective, key) in [(false, "navbar.orthographic"), (true, "navbar.perspective")] {
        let mut item = row(
            key,
            app.tr_by_id(key),
            "perspective",
            if perspective { "view:projection" } else { "view:orthographic" },
            !app.ui.auto_ortho_faces && app.ui.perspective == perspective,
        );
        item.enabled = !projection_locked(app);
        item.tip = projection_locked(app).then(|| tr!(app, "nav.perspective.sketch").to_owned());
        entries.push(item);
    }
    entries.push(ui_kit::Item::sep());
    for (id, label, on) in [
        ("auto_ortho_faces", "Perspective while orbiting, ortho on faces", app.ui.auto_ortho_faces),
        ("tool_cursor", "Show tool at cursor", app.ui.tool_cursor),
    ] {
        entries.push(row(id, solidcraft_ui_text::tr_label(label), "select", &format!("view:{id}"), on));
    }
    // The View angles readout under the orientation gizmo (#6032).
    let mut angles = row("view_angles", tr!(app, "ui.view_angles"), "select", "view:view_angles", app.preferences.show_view_angles);
    angles.tip = Some(tr!(app, "ui.view_angles_help").to_owned());
    entries.extend([angles, ui_kit::Item::sep(), ui_kit::Item::heading(tr!(app, "navbar.assistant"))]);
    entries.push(row("agent_cursor", tr!(app, "navbar.agent_cursor"), "select", "view:agent_cursor", app.ui.agent_cursor.show));
    if crate::agent_chat::shown(app) {
        entries.push(row("agent_chat", tr!(app, "navbar.agent_chat"), "agent_chat", "view:agent_chat", app.agent_chat.open));
    }
    Menu { entries, close_on_pick: false }
}

/// A View menu pick.
fn display_pick(app: &mut SolveApp, item: &str) {
    match item {
        "performance" | "quality" => {
            let _ = app.run("view.graphics_preset", json!({"preset":item}));
        }
        "off" | "ellipse" | "projected" => {
            let _ = app.run("view.ground_shadow", json!({"mode":item}));
        }
        "navbar.orthographic" | "navbar.perspective" => {
            set_projection(app, item == "navbar.perspective");
        }
        "auto_ortho_faces" => app.ui.auto_ortho_faces = !app.ui.auto_ortho_faces,
        "tool_cursor" => app.ui.tool_cursor = !app.ui.tool_cursor,
        "view_angles" => {
            let _ = app.run("view.angle_readout", json!({"enabled": !app.preferences.show_view_angles}));
        }
        "origin_axes_across_view" => {
            let _ = app.run("view.origin_axes_across_view", json!({"enabled": !app.preferences.origin_axes_across_view}));
        }
        "scale_bar" => {
            let _ = app.run("view.scale_bar", json!({"enabled": !app.preferences.scale_bar}));
        }
        "browser_tree" => {
            let _ = app.run("view.browser", json!({}));
        }
        "intent_shown" => {
            let _ = app.run("intent.show", json!({}));
        }
        "timeline" => {
            let _ = app.run("view.timeline", json!({}));
        }
        "agent_cursor" => app.ui.agent_cursor.show = !app.ui.agent_cursor.show,
        "agent_chat" => {
            app.agent_chat.open = !app.agent_chat.open;
        }
        id => {
            if let Some(slot) = navigation_bar::find(id) {
                activate(app, slot);
            }
        }
    }
||||||| 21fcb5c0bd
fn menu_row(id: impl Into<String>, label: impl Into<String>, icon: impl Into<String>, target: impl Into<String>) -> ui_kit::Item {
    let (id, label, icon, target) = (id.into(), label.into(), icon.into(), target.into());
    let mut item = ui_kit::Item::action(&id, &label, &icon);
    if !target.is_empty() {
        item.aliases.push(target);
    }
    item
}

/// The rows of the menu slot `id` opens (none for an unknown one, which closes it).
fn menu(app: &SolveApp, id: &str, zoom: f32) -> Menu {
    match id {
        SHEET_ZOOM => Menu {
            entries: vec![
                {
                    let mut item = menu_row("percent", tr!(app, "ui.sheet_page.zoom"), "", "sheet:zoom");
                    item.number = Some(ui_kit::MenuNumber { value: f64::from(zoom), min: 5.0, max: 3200.0, speed: 1.0, suffix: " %".into() });
                    item.keep_open = true;
                    item
                },
                menu_row("actual", tr!(app, "ui.sheet_page.actual_size"), "zoom", "sheet:actual_size"),
                menu_row("fit", tr!(app, "ui.sheet_page.fit"), "fit", "sheet:fit"),
            ],
            close_on_pick: true,
        },
        SELECTION_MODE => selection_menu(app),
        "visual_style" => style_menu(app),
        "display" => display_menu(app),
        _ => Menu::default(),
    }
}

/// "What a click picks": the five modes that pick from the model, then sketch geometry. A pick
/// runs `select.mode` and closes the menu.
fn selection_menu(app: &SolveApp) -> Menu {
    use solidcraft_engine::PickMode;
    let mut entries = vec![ui_kit::Item::heading(tr!(app, "navbar.selection.heading"))];
    for (mode, icon) in crate::navigation_slots::selection_mode_icons() {
        if mode == PickMode::Sketch {
            entries.push(ui_kit::Item::sep());
        }
        let id = crate::selection_mode::id(mode);
        let mut row = menu_row(&id, app.tr_by_id(crate::selection_mode::label_id(mode)), icon, format!("nav:selection:{id}"));
        row.selected = app.ui.pick_mode == mode;
        row.checked = Some(row.selected);
        row.radio = true;
        entries.push(row);
    }
    entries.extend([ui_kit::Item::sep(), pick_filters_row(app)]);
    Menu { entries, close_on_pick: true }
}

/// The detailed pick, one row deep: which kinds of object a click can take, and the drag shape.
/// Its flyout stays open, as several filters are often changed in one visit.
fn pick_filters_row(app: &SolveApp) -> ui_kit::Item {
    let off = crate::selection_mode::filters_off(app);
    let filter = |id: &str, label: &str, indent: bool| {
        let mut row = menu_row(format!("filter:{id}"), label, "", format!("nav:filter:{id}"));
        row.checked = Some(!app.ui.pick_off.iter().any(|x| x == id));
        row.indent = usize::from(indent);
        row
    };
    let mut entries = vec![ui_kit::Item::heading(tr!(app, "navbar.filters_solid"))];
    entries.extend(crate::selection_mode::SOLID_FILTERS.iter().map(|(id, label)| filter(id, solidcraft_ui_text::tr_label(label), false)));
    entries.extend([ui_kit::Item::sep(), ui_kit::Item::heading(tr!(app, "navbar.filters_sketch"))]);
    entries.extend(crate::selection_mode::SKETCH_FILTERS.iter().map(|(id, key, indent)| filter(id, app.tr_by_id(key), *indent)));
    entries.extend([
        ui_kit::Item::sep(),
        ui_kit::Item::heading(tr!(app, "navbar.filters_shape")),
        {
            let mut item = menu_row("shape:0", tr!(app, "navbar.shape_rectangle"), "", "nav:shape:rectangle");
            item.checked = Some(!app.ui.lasso_select);
            item.radio = true;
            item.keep_open = true;
            item
        },
        {
            let mut item = menu_row("shape:1", tr!(app, "navbar.shape_lasso"), "", "nav:shape:lasso");
            item.checked = Some(app.ui.lasso_select);
            item.radio = true;
            item.keep_open = true;
            item
        },
        ui_kit::Item::sep(),
        menu_row("filters_reset", tr!(app, "navbar.filters_reset"), "reset", "nav:filter:reset"),
    ]);
    let mut row = menu_row("pick_filters", tr!(app, "navbar.pick_filters"), "filter", "nav:selection:pick_filters");
    row.shortcut = if off > 0 { tr!("navbar.filters_off", count = &off.to_string()) } else { String::new() };
    row.children = entries;
    row.keep_open = true;
    row
}

/// Visual style: the four styles, then Translucent (later); a pick closes the menu.
fn style_menu(app: &SolveApp) -> Menu {
    let mut entries: Vec<ui_kit::Item> = crate::navigation_slots::VISUAL_STYLES
        .iter()
        .enumerate()
        .map(|(index, (style, _))| {
            let mut row = menu_row(
                *style,
                app.tr_by_id(&format!("navbar.style.{style}")),
                crate::navigation_slots::visual_style_icon(index as u8),
                format!("nav:style:{style}"),
            );
            row.selected = app.ui.visual_style == index as u8;
            row.checked = Some(row.selected);
            row.radio = true;
            row
        })
        .collect();
    entries.push(ui_kit::Item::sep());
    let mut later = menu_row("translucent", tr!(app, "navbar.translucent"), "style_translucent", "");
    later.enabled = false;
    later.shortcut = tr!(app, "navbar.later").to_owned();
    entries.push(later);
    Menu { entries, close_on_pick: true }
}

/// The View menu: graphics preset, what the view shows, projection, cursor and the assistant.
fn display_menu(app: &SolveApp) -> Menu {
    let row = |id: &str, label: &str, icon: &str, target: &str, selected: bool| {
        let mut row = menu_row(id, label, icon, target);
        row.selected = selected;
        row.checked = Some(selected);
        row
    };
    let mut entries = vec![ui_kit::Item::heading(tr!(app, "navbar.graphics"))];
    let current = crate::prefs::graphics_preset(&app.preferences);
    let mut preset = menu_row("preset", tr!(app, "navbar.preset"), "", "view:graphics_preset");
    preset.shortcut = app.tr_by_id(&format!("ui.graphics_{current}")).to_owned();
    preset.children = [("performance", "ui.graphics_performance"), ("quality", "ui.graphics_quality")]
        .into_iter()
        .map(|(id, label)| {
            let mut item = row(id, app.tr_by_id(label), "", &format!("view:graphics_preset:{id}"), current == id);
            item.radio = true;
            item
        })
        .collect();
    entries.extend([preset, ui_kit::Item::sep(), ui_kit::Item::heading(tr!(app, "navbar.show"))]);
    for id in ["grid", "ground_shadow", "ambient_occlusion"] {
        let Some(slot) = navigation_bar::find(id) else { continue };
        entries.push(row(
            slot.id,
            app.tr_by_id(slot.label),
            slot.current_icon(crate::navigation_slots::value(&app.ui, slot)),
            &format!("view:{id}"),
            selected(app, slot.id),
        ));
    }
    let mode = crate::prefs::ground_shadow_mode(app);
    let key = match mode {
        "off" => "ui.ground_shadow_off",
        "projected" => "ui.ground_shadow_projected",
        _ => "ui.ground_shadow_ellipse",
    };
    let mut style = menu_row("ground_shadow_style", tr!(app, "ui.ground_shadow_style"), "", "view:ground_shadow_style");
    style.shortcut = app.tr_by_id(key).to_owned();
    style.children = [("off", "ui.ground_shadow_off"), ("ellipse", "ui.ground_shadow_ellipse"), ("projected", "ui.ground_shadow_projected")]
        .into_iter()
        .map(|(value, label)| {
            let mut item = row(value, app.tr_by_id(label), "", &format!("view:ground_shadow:{value}"), mode == value);
            item.radio = true;
            item
        })
        .collect();
    entries.push(style);
    let mut axes = row(
        "origin_axes_across_view",
        tr!(app, "prefs.origin_axes_across_view"),
        "origin",
        "view:origin_axes_across_view",
        app.preferences.origin_axes_across_view,
    );
    axes.tip = Some(tr!(app, "prefs.origin_axes_across_view_help").to_owned());
    entries.push(axes);
    // The scale bar in the view's bottom left corner (#375).
    let mut scale_bar = row("scale_bar", tr!(app, "view.scale_bar"), "measure", "view:scale_bar_toggle", app.preferences.scale_bar);
    scale_bar.tip = Some(tr!(app, "view.scale_bar_help").to_owned());
    entries.push(scale_bar);
    // The Browser tree panel closes from its own host menu, which left no way back (#16058).
    let mut browser = row("browser_tree", tr!(app, "cmd.view_browser"), "list", "view:browser_tree", crate::browser::panel_open(app));
    browser.tip = Some(tr!(app, "help.view.browser").to_owned());
    entries.push(browser);
    // The History timeline bar closes from its own host menu too, so keep a toggle here (#25216).
    let mut timeline = row("timeline", tr!(app, "cmd.view_timeline"), "list", "view:timeline", crate::timeline::panel_open(app));
    timeline.tip = Some(tr!(app, "help.view.timeline").to_owned());
    entries.push(timeline);
    entries.extend([ui_kit::Item::sep(), ui_kit::Item::heading(tr!(app, "navbar.projection_heading"))]);
    for (perspective, key) in [(false, "navbar.orthographic"), (true, "navbar.perspective")] {
        let mut item = row(
            key,
            app.tr_by_id(key),
            "perspective",
            if perspective { "view:projection" } else { "view:orthographic" },
            !app.ui.auto_ortho_faces && app.ui.perspective == perspective,
        );
        item.enabled = !projection_locked(app);
        item.tip = projection_locked(app).then(|| tr!(app, "nav.perspective.sketch").to_owned());
        entries.push(item);
    }
    entries.push(ui_kit::Item::sep());
    for (id, label, on) in [
        ("auto_ortho_faces", "Perspective while orbiting, ortho on faces", app.ui.auto_ortho_faces),
        ("tool_cursor", "Show tool at cursor", app.ui.tool_cursor),
    ] {
        entries.push(row(id, solidcraft_ui_text::tr_label(label), "select", &format!("view:{id}"), on));
    }
    // The View angles readout under the orientation gizmo (#6032).
    let mut angles = row("view_angles", tr!(app, "ui.view_angles"), "select", "view:view_angles", app.preferences.show_view_angles);
    angles.tip = Some(tr!(app, "ui.view_angles_help").to_owned());
    entries.extend([angles, ui_kit::Item::sep(), ui_kit::Item::heading(tr!(app, "navbar.assistant"))]);
    entries.push(row("agent_cursor", tr!(app, "navbar.agent_cursor"), "select", "view:agent_cursor", app.ui.agent_cursor.show));
    if crate::agent_chat::shown(app) {
        entries.push(row("agent_chat", tr!(app, "navbar.agent_chat"), "agent_chat", "view:agent_chat", app.agent_chat.open));
    }
    Menu { entries, close_on_pick: false }
}

/// A View menu pick.
fn display_pick(app: &mut SolveApp, item: &str) {
    match item {
        "performance" | "quality" => {
            let _ = app.run("view.graphics_preset", json!({"preset":item}));
        }
        "off" | "ellipse" | "projected" => {
            let _ = app.run("view.ground_shadow", json!({"mode":item}));
        }
        "navbar.orthographic" | "navbar.perspective" => {
            set_projection(app, item == "navbar.perspective");
        }
        "auto_ortho_faces" => app.ui.auto_ortho_faces = !app.ui.auto_ortho_faces,
        "tool_cursor" => app.ui.tool_cursor = !app.ui.tool_cursor,
        "view_angles" => {
            let _ = app.run("view.angle_readout", json!({"enabled": !app.preferences.show_view_angles}));
        }
        "origin_axes_across_view" => {
            let _ = app.run("view.origin_axes_across_view", json!({"enabled": !app.preferences.origin_axes_across_view}));
        }
        "scale_bar" => {
            let _ = app.run("view.scale_bar", json!({"enabled": !app.preferences.scale_bar}));
        }
        "browser_tree" => {
            let _ = app.run("view.browser", json!({}));
        }
        "timeline" => {
            let _ = app.run("view.timeline", json!({}));
        }
        "agent_cursor" => app.ui.agent_cursor.show = !app.ui.agent_cursor.show,
        "agent_chat" => {
            app.agent_chat.open = !app.agent_chat.open;
        }
        id => {
            if let Some(slot) = navigation_bar::find(id) {
                activate(app, slot);
            }
        }
    }
=======
/// "What a click picks": the selection filter module's modes, then its pick filters.
fn selection_menu(app: &SolveApp) -> nav_bar::Menu {
    nav_bar::Menu { entries: app.selection_filter_rows(ui_kit::present::selection_filter::Placement::Navigation), close_on_pick: true }
>>>>>>> origin/main
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::view_navigation::{ViewNavigation, set_projection};
    use crate::navigation_bar::*;
    use crate::navigation_slots::CATALOGUE;
    use crate::ui_intent::Module;
    use serde_json::json;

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
}
