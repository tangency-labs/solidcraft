//! Choice elements for dense cards; see `docs/ui-kit.md` for tokens and usage.
use super::{
    layout::{label, row_label_tooltip, section},
    metrics::*,
    text::paint_text,
};
use crate::BackingTooltipExt as _;
use crate::{Container, Surface};
use egui::{Ui, vec2};
use solidcraft_theme::Tokens;

/// Text segments retain mixed states and optional compact clipping instead of dropdown fallback.
#[derive(Default)]
pub struct Segments<'a> {
    /// PageSwitch presentation; normal segmented form choices keep their existing appearance.
    pub page_switch: bool,
    pub counts: &'a [usize],
    pub reduced_motion: bool,
    /// Explicit focus requested by the owning form when a setting is opened for editing.
    pub focus: Option<usize>,
    /// Per-option availability; omitted entries are enabled. Unavailable options stay faded.
    pub enabled: &'a [bool],
    /// Optional per-option refusal reasons. Disabled options remain visible and explain why.
    pub disabled: &'a [Option<&'a str>],
    /// Optional stable scenario targets, independent of translated option labels.
    pub targets: &'a [&'a str],
    /// Optional leading icons retain the same text-segment geometry and accessibility.
    pub icons: &'a [&'a str],
    pub workspace_accent: bool,
    pub dense: bool,
    pub small: bool,
    pub states: &'a [bool],
    /// Per-segment disabled explanation; unavailable choices remain visible.
    pub disabled_reasons: &'a [Option<&'a str>],
    pub compact: bool,
    pub primary: bool,
    pub intrinsic: bool,
    pub proportional: bool,
    /// Draws each segment's symbol (painter, segment rect, index, ink) in place of its label. The
    /// labels stay the hover text, the accessible names and the handles.
    pub glyphs: Option<&'a dyn Fn(&egui::Painter, egui::Rect, usize, egui::Color32)>,
}

pub fn segmented(ui: &mut Ui, selected: &mut usize, options: &[&str], config: Segments<'_>) -> bool {
    super::settings_search::note_unlabelled(ui, options);
    if super::settings_search::suppress_chrome(ui) && !super::settings_search::texts_hit(ui, options) {
        return false;
    }
    if super::settings_search::querying(ui) && !super::settings_search::shows_all(ui) {
        super::settings_search::reveal(ui);
    }
    let Segments {
        page_switch,
        counts,
        reduced_motion,
        focus,
        enabled,
        disabled,
        targets,
        icons,
        workspace_accent,
        dense,
        small,
        states,
        disabled_reasons,
        compact,
        primary,
        intrinsic,
        proportional,
        glyphs,
    } = config;
    let accent = solidcraft_theme::TabAccent::current(ui.ctx());
    let t = Tokens::get();
    let catalog = super::layout::in_catalog(ui);
    let font_size = if small || catalog { t.font_small } else { t.font_label };
    // Callers pass English source labels or text they translated; either way a segment shows it
    // translated, as the dropdown it falls back to does. Handles keep the option as passed.
    let shown: Vec<&str> = options.iter().map(|option| solidcraft_ui_text::tr_label(option)).collect();
    let natural = segment_widths(ui, &shown, icons, counts, page_switch, font_size);
    let total = natural.iter().sum::<f32>() + if page_switch { t.space_2 * 2.0 } else { 0.0 };
    let segment_width = dimension(ui.available_width()) / options.len().max(1) as f32;
    let widest = shown
        .iter()
        .map(|option| ui.painter().layout_no_wrap((*option).to_owned(), crate::type_face::semibold(font_size), t.form_ink).size().x)
        .fold(0.0, f32::max);
    // Equal segments need the room of the widest, segments as wide as their own words that of them
    // all. Proportional ones shrink together, for as long as each word still fits its segment.
    let need = if intrinsic {
        total
    } else if proportional {
        total * natural.iter().map(|width| 1.0 - t.space_16 / width.max(t.space_16)).fold(0.0, f32::max)
    } else {
        (widest + 2.0 * t.space_8) * options.len() as f32
    };
    if enabled.is_empty()
        && disabled.is_empty()
        && disabled_reasons.is_empty()
        && !compact
        && !super::fits_steadily(ui, label(ui), need, segment_width * options.len() as f32)
    {
        let before = *selected;
        let id = format!("segments_fallback_{}", label(ui));
        let picked = super::fields::dropdown_in_place_of_segments(ui, &id, selected, options, targets);
        return picked || *selected != before;
    }
    let desired = if intrinsic { total.min(dimension(ui.available_width())) } else { dimension(ui.available_width()) };
    let (rect, response) = ui.allocate_exact_size(
        vec2(
            desired,
            if page_switch {
                t.control_height + t.space_2
            } else if catalog {
                t.space_16
            } else if small {
                t.control_height - t.space_4
            } else if dense {
                t.control_height - t.space_2
            } else {
                row_height()
            },
        ),
        egui::Sense::hover(),
    );
    if page_switch {
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TabList, ui.is_enabled(), label(ui)));
    }
    if page_switch {
        ui.painter().rect(rect, t.radius_lg, t.field, t.control_border_stroke(t.control_border), egui::StrokeKind::Inside);
    } else {
        ui.painter().rect_filled(rect, t.control_radius, t.control_fill);
    }
    let highlight = page_switch.then(|| ui.painter().add(egui::Shape::Noop));
    let mut page_rects = Vec::new();
    let equal_width = rect.width() / options.len().max(1) as f32;
    let mut clicked = false;
    let inset = if page_switch { t.space_2 } else { 0.0 };
    let mut x = rect.left() + inset;
    let usable = (rect.width() - inset * 2.0).max(0.0);
    let natural_total = natural.iter().sum::<f32>();
    for (index, (option, text)) in options.iter().zip(&shown).enumerate() {
        let width = if (intrinsic || proportional) && natural_total > 0.0 {
            natural.get(index).copied().unwrap_or(0.0) * usable / natural_total
        } else {
            equal_width
        };
        let segment = egui::Rect::from_min_size(egui::pos2(x, rect.top()), vec2(width, rect.height()));
        if page_switch {
            page_rects.push(segment);
        }
        x += width;
        let reason = disabled_reasons.get(index).copied().flatten().or_else(|| disabled.get(index).copied().flatten());
        let id = ui.make_persistent_id(("segment", index));
        let mut segment_ui = ui.new_child(egui::UiBuilder::new().max_rect(segment));
        if !enabled.get(index).copied().unwrap_or(true) || reason.is_some() {
            segment_ui.disable();
        }
        let ui = &mut segment_ui;
        let segment_enabled = ui.is_enabled();
        let response = ui.interact(segment, id, egui::Sense::click());
        if focus == Some(index) && segment_enabled && ui.is_visible() && ui.is_rect_visible(segment) {
            response.request_focus();
        }
        let on = states.get(index).copied().unwrap_or(*selected == index);
        let rounding = egui::CornerRadius {
            nw: if index == 0 { t.control_radius } else { 0 },
            sw: if index == 0 { t.control_radius } else { 0 },
            ne: if index + 1 == options.len() { t.control_radius } else { 0 },
            se: if index + 1 == options.len() { t.control_radius } else { 0 },
        };
        if !page_switch && (on || response.hovered()) {
            ui.painter().rect_filled(
                segment,
                rounding,
                if on && primary {
                    t.form_primary
                } else if on && workspace_accent {
                    accent.soft
                } else if on {
                    t.selected_bg
                } else {
                    t.hover
                },
            );
        }
        if !page_switch && index > 0 {
            ui.painter().vline(segment.left(), segment.y_range(), t.control_border_stroke(t.control_border));
        }
        let font = if on { crate::type_face::semibold(font_size) } else { egui::FontId::proportional(font_size) };
        let galley = ui.painter().layout_no_wrap((*text).to_string(), font.clone(), t.form_ink);
        let icon_width = if icons.get(index).is_some() { t.space_14 + t.space_6 } else { 0.0 };
        let count_width =
            if page_switch { counts.get(index).map_or(0.0, |count| super::page_switch::badge_width(ui, *count) + t.space_6) } else { 0.0 };
        let text_rect = egui::Rect::from_min_size(
            egui::pos2(segment.center().x - (galley.size().x + icon_width + count_width) / 2.0 + icon_width, segment.top()),
            vec2(galley.size().x, segment.height()),
        );
        if let Some(icon) = icons.get(index) {
            crate::icons::paint_ink(
                ui.painter(),
                egui::Rect::from_center_size(
                    egui::pos2(text_rect.left() - t.space_6 - t.space_14 / 2.0, segment.center().y),
                    vec2(t.space_14, t.space_14),
                ),
                icon,
                if on && workspace_accent { accent.ink } else { t.form_ink },
            );
        }
        let text_rect = if compact { text_rect.intersect(segment.shrink2(vec2(t.space_4, 0.0))) } else { text_rect };
        let ink = if !segment_enabled {
            t.form_dim
        } else if page_switch {
            if on { t.form_primary } else { t.form_dim }
        } else if on && primary {
            t.on_accent
        } else if on && workspace_accent {
            accent.ink
        } else if on {
            t.selected_ink
        } else {
            t.form_ink
        };
        match glyphs {
            Some(glyph) => glyph(ui.painter(), segment.shrink2(vec2(t.space_4, t.space_2)), index, ink),
            None => paint_text(ui, text_rect, text, font, ink, false),
        };
        if page_switch && let Some(count) = counts.get(index) {
            super::page_switch::badge(
                ui,
                egui::Rect::from_min_size(
                    egui::pos2(text_rect.right() + t.space_6, segment.top()),
                    vec2((count_width - t.space_6).max(0.0), segment.height()),
                ),
                *count,
                on,
            );
        }
        if !page_switch {
            t.button_bevel_with_radius(ui, &response, on, rounding);
        } else if response.has_focus() {
            ui.painter().rect_stroke(segment.shrink(t.space_2), t.control_radius, t.control_border_stroke(t.form_primary), egui::StrokeKind::Inside);
        }
        let accessible =
            if page_switch { counts.get(index).map(|count| format!("{text} {count}")).unwrap_or_else(|| text.to_string()) } else { text.to_string() };
        response.widget_info(|| {
            egui::WidgetInfo::selected(if page_switch { egui::Role::Tab } else { egui::Role::Button }, segment_enabled, on, accessible.as_str())
        });
        solidcraft_ui_registry::publish_target(&format!("dialog:{}:{option}", label(ui)), segment);
        if let Some(target) = targets.get(index) {
            let visible = segment.intersect(ui.clip_rect());
            if visible.is_positive() {
                solidcraft_ui_registry::publish_target(target, visible);
            }
        }
        let response =
            if let Some(reason) = reason { response.backing_on_disabled_hover_text(reason) } else { response.backing_on_hover_text(*text) };
        if response.clicked() && segment_enabled {
            *selected = index;
            clicked = true;
        }
    }
    if let Some(slot) = highlight
        && let Some(target) = page_rects.get(*selected)
    {
        ui.painter().set(slot, super::page_switch::highlight(ui, rect, *target, reduced_motion));
    }
    if !page_switch && t.borders.bevel.is_none() {
        ui.painter().rect_stroke(
            rect,
            t.control_radius,
            t.control_border_stroke(if options.len() == 1 && states.first() == Some(&true) { t.form_primary } else { t.control_border }),
            egui::StrokeKind::Inside,
        );
    }
    solidcraft_ui_registry::publish_target_as(&format!("dialog:{}", label(ui)), &format!("dialog:segments:{}", label(ui)), rect);
    clicked
}

pub(super) fn segment_widths(ui: &Ui, shown: &[&str], icons: &[&str], counts: &[usize], page: bool, font_size: f32) -> Vec<f32> {
    let t = Tokens::get();
    shown
        .iter()
        .enumerate()
        .map(|(index, option)| {
            ui.painter().layout_no_wrap((*option).to_owned(), crate::type_face::semibold(font_size), t.form_ink).size().x.ceil()
                + if page { t.space_24 } else { t.space_16 }
                + if icons.get(index).is_some() { t.space_14 + t.space_6 + t.space_4 } else { 0.0 }
                + if page { counts.get(index).map_or(0.0, |count| super::page_switch::badge_width(ui, *count) + t.space_6) } else { 0.0 }
        })
        .collect()
}
/// One segment of [`segmented_icons`]: a stable key (also the accessible fallback text), the icon
/// master to draw and the hover text. The icon's colours come from the palette (its roles and the
/// accent assigned to its id in `palette.toml`), not from the caller. A segment that is not
/// `enabled` is drawn dimmed and takes no click; its hover text says why.
pub struct IconSegment {
    pub key: &'static str,
    pub icon: &'static str,
    pub tip: String,
    pub enabled: bool,
}

/// A row of equal icon segments in the segmented control's frame. `states` says which segments are on
/// (several may be, for a mixed selection); without it `selected` is. True when a segment was clicked.
/// Equal icon choices with mixed state. Tokens: `segmented tokens, space_4/12, icon/fill, accent; icon palette`.
pub fn segmented_icons(ui: &mut Ui, selected: &mut usize, options: &[IconSegment], states: &[bool]) -> bool {
    let t = Tokens::get();
    let catalog = super::layout::in_catalog(ui);
    let accent = solidcraft_theme::TabAccent::current(ui.ctx());
    let (rect, _) =
        ui.allocate_exact_size(vec2(dimension(ui.available_width()), if catalog { t.space_24 } else { row_height() }), egui::Sense::hover());
    if !catalog {
        ui.painter().rect_filled(rect, t.control_radius, t.control_fill);
    }
    let width = rect.width() / options.len().max(1) as f32;
    let rtl = ui.layout().main_dir() == egui::Direction::RightToLeft;
    let mut clicked = false;
    for (index, option) in options.iter().enumerate() {
        let column = if rtl { options.len() - 1 - index } else { index };
        let segment = egui::Rect::from_min_size(rect.min + vec2(column as f32 * width, 0.0), vec2(width, rect.height()));
        let sense = if option.enabled { egui::Sense::click() } else { egui::Sense::hover() };
        let response = ui.interact(segment, ui.make_persistent_id(("icon_segment", index)), sense);
        let on = states.get(index).copied().unwrap_or(*selected == index);
        let rounding = egui::CornerRadius {
            nw: if column == 0 { t.control_radius } else { 0 },
            sw: if column == 0 { t.control_radius } else { 0 },
            ne: if column + 1 == options.len() { t.control_radius } else { 0 },
            se: if column + 1 == options.len() { t.control_radius } else { 0 },
        };
        if on || response.hovered() {
            ui.painter().rect_filled(
                segment,
                rounding,
                if on && catalog {
                    accent.soft
                } else if on {
                    t.selected_bg
                } else {
                    t.hover
                },
            );
        }
        if column > 0 && !catalog {
            ui.painter().vline(segment.left(), segment.y_range(), t.control_border_stroke(t.control_border));
        }
        // A square icon area inside the segment: dash gaps and dots need the room to read apart.
        let side = (segment.width().min(segment.height()) - t.space_4).max(t.space_12);
        let icon_rect = egui::Rect::from_center_size(segment.center(), vec2(side, side));
        if catalog {
            let icon_rect = egui::Rect::from_center_size(segment.center(), vec2(t.space_14, t.space_14));
            crate::icons::paint_ink(ui.painter(), icon_rect, option.icon, if on { accent.ink } else { t.form_dim });
        } else {
            let dim = if option.enabled { 1.0 } else { 0.35 };
            crate::icons::paint_icon(ui.painter(), icon_rect, option.icon, dim * f32::from(t.icon.a()) / 255.0);
        }
        t.button_bevel_with_radius(ui, &response, on, rounding);
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled() && option.enabled, on, option.key));
        solidcraft_ui_registry::publish_handle(&format!("dialog:{}:{}", label(ui), option.key), segment.center());
        solidcraft_ui_registry::publish_target(option.key, segment);
        let response = response.backing_on_hover_text(&option.tip);
        if response.clicked() {
            *selected = index;
            clicked = true;
        }
    }
    if !catalog && t.borders.bevel.is_none() {
        ui.painter().rect_stroke(rect, t.control_radius, t.control_border_stroke(t.control_border), egui::StrokeKind::Inside);
    }
    solidcraft_ui_registry::publish_target_as(&format!("dialog:{}", label(ui)), &format!("dialog:segments:{}", label(ui)), rect);
    clicked
}

/// One choice of a form whose options are icons standing side by side: every option is in view
/// and one click away. `icons` go with `options` in their order; hovering an icon names its
/// option, which is also its accessible name, and shows the row's help under the name. The row is
/// one stop for Tab, at the chosen option, and the arrow keys choose the option beside it. True when an option was chosen, the one
/// already chosen included. The handle `dialog:<row>` stands on the chosen option, and
/// `dialog:<row>:<option>` on each. Tokens: `segmented tokens, space_2/4/12, form_primary; icon palette`.
pub fn icon_options(ui: &mut Ui, selected: &mut usize, options: &[&str], icons: &[&str]) -> bool {
    let t = Tokens::get();
    let row = label(ui).to_string();
    let help = row_label_tooltip(ui).map(str::to_owned);
    let (rect, _) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), row_height()), egui::Sense::hover());
    ui.painter().rect_filled(rect, t.control_radius, t.control_fill);
    let last = options.len().saturating_sub(1);
    let width = rect.width() / options.len().max(1) as f32;
    let rtl = ui.layout().main_dir() == egui::Direction::RightToLeft;
    let column_of = |index: usize| if rtl { last.saturating_sub(index) } else { index };
    let segment_of = |index: usize| egui::Rect::from_min_size(rect.min + vec2(column_of(index) as f32 * width, 0.0), vec2(width, rect.height()));
    let mut picked = false;
    // An arrow chooses before the row is drawn, so the whole row shows the new choice.
    let mut current = (*selected).min(last);
    let id = ui.make_persistent_id(("icon_option", current));
    if ui.is_enabled()
        && ui.memory(|memory| memory.has_focus(id))
        && let Some(next) = arrow_choice(ui, id, current, last, rtl)
    {
        let chosen = ui.make_persistent_id(("icon_option", next));
        ui.memory_mut(|memory| memory.request_focus(chosen));
        ui.ctx().request_repaint();
        (*selected, current, picked) = (next, next, true);
    }
    let mut focused = false;
    for (index, option) in options.iter().enumerate() {
        let column = column_of(index);
        let segment = segment_of(index);
        // Only the chosen option takes the focus, so Tab goes on to the next row.
        let sense = if index == current { egui::Sense::click() } else { egui::Sense::CLICK };
        let response = ui.interact(segment, ui.make_persistent_id(("icon_option", index)), sense);
        let on = *selected == index;
        let rounding = egui::CornerRadius {
            nw: if column == 0 { t.control_radius } else { 0 },
            sw: if column == 0 { t.control_radius } else { 0 },
            ne: if column == last { t.control_radius } else { 0 },
            se: if column == last { t.control_radius } else { 0 },
        };
        if on || response.hovered() {
            ui.painter().rect_filled(segment, rounding, if on { t.selected_bg } else { t.hover });
        }
        if column > 0 {
            ui.painter().vline(segment.left(), segment.y_range(), t.control_border_stroke(t.control_border));
        }
        if let Some(icon) = icons.get(index) {
            let side = (segment.width().min(segment.height()) - t.space_4).max(t.space_12);
            let dim = if ui.is_enabled() { 1.0 } else { 0.35 };
            let at = egui::Rect::from_center_size(segment.center(), vec2(side, side));
            crate::icons::paint_icon(ui.painter(), at, icon, dim * f32::from(t.icon.a()) / 255.0);
        }
        t.button_bevel_with_radius(ui, &response, on, rounding);
        if response.has_focus() {
            ui.painter().rect_stroke(segment.shrink(t.space_2), t.control_radius, t.control_border_stroke(t.form_primary), egui::StrokeKind::Inside);
        }
        let name = solidcraft_ui_text::tr_label(option);
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, name));
        solidcraft_ui_registry::publish_target(&format!("dialog:{row}:{option}"), segment);
        if index == current {
            focused = response.has_focus();
        }
        let response = match &help {
            Some(help) => response.backing_on_hover_text(format!("{name}\n\n{help}")),
            None => response.backing_on_hover_text(name),
        };
        if response.clicked() {
            *selected = index;
            picked = true;
            // Enter on an option chooses it and leaves the form open.
            if !response.clicked_by(egui::PointerButton::Primary) {
                ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            }
        }
    }
    solidcraft_ui_registry::publish_handle(&format!("dialog:{row}"), segment_of((*selected).min(last)).center());
    // The focus goes with a clicked choice. egui takes it back from an option drawn as not chosen, so it
    // moves once the whole row is drawn.
    if focused && *selected != current {
        let chosen = ui.make_persistent_id(("icon_option", *selected));
        ui.memory_mut(|memory| memory.request_focus(chosen));
        ui.ctx().request_repaint();
    }
    if t.borders.bevel.is_none() {
        ui.painter().rect_stroke(rect, t.control_radius, t.control_border_stroke(t.control_border), egui::StrokeKind::Inside);
    }
    solidcraft_ui_registry::publish_rect(&format!("dialog:segments:{row}"), rect);
    picked
}

/// The option an arrow key moves to from `current` in a focused row of [`icon_options`], whose
/// focused option is `id`; None without an arrow key or at the row's end. In a right-to-left row
/// Left goes on and Right goes back.
fn arrow_choice(ui: &Ui, id: egui::Id, current: usize, last: usize, rtl: bool) -> Option<usize> {
    use egui::{Key, Modifiers};
    // The arrows act on the row here, where egui would move the focus to another control.
    let arrows = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
    ui.memory_mut(|memory| memory.set_focus_lock_filter(id, arrows));
    let (onward, back) = if rtl { (Key::ArrowLeft, Key::ArrowRight) } else { (Key::ArrowRight, Key::ArrowLeft) };
    let (forward, backward) = ui.input_mut(|input| {
        let mut pressed = |key| input.consume_key(Modifiers::NONE, key);
        (pressed(onward) | pressed(Key::ArrowDown), pressed(back) | pressed(Key::ArrowUp))
    });
    if forward || backward {
        // The filter holds from the frame after the focus arrives. An arrow before that has
        // already started a move of the focus, which stops here.
        ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }
    let next = match (forward, backward) {
        (true, false) => current.saturating_add(1).min(last),
        (false, true) => current.saturating_sub(1),
        _ => current,
    };
    (next != current).then_some(next)
}

/// How many columns of a checkbox grid fit their labels: `wanted`, or fewer, down to one,
/// when the widest label (`label_widths`, each with its box and gap in `lead`) is wider than a
/// column of `available` width with `gap` between columns (#11089).
fn fitting_columns(label_widths: &[f32], lead: f32, available: f32, gap: f32, wanted: usize) -> usize {
    let widest = label_widths.iter().copied().fold(0.0_f32, f32::max);
    (2..=wanted.max(1)).rev().find(|&columns| (available - gap * (columns - 1) as f32) / columns as f32 + 1e-3 >= lead + widest).unwrap_or(1)
}

/// Compact checkbox options in bounded columns. Tokens: `form_checkbox_height, control_fill/border, radius_sm, accent, on_accent, font_body, text, space_2/3/6/8/14`.
pub fn checkbox_grid(ui: &mut Ui, items: &mut [(&str, &mut bool)], columns: usize) {
    checkbox_grid_enabled(ui, items, columns, |_| true);
}

/// [`checkbox_grid`] with the items whose label `enabled` rejects drawn disabled; gives each item's response, in order. Tokens: `checkbox_grid tokens`.
pub fn checkbox_grid_enabled(ui: &mut Ui, items: &mut [(&str, &mut bool)], columns: usize, enabled: impl Fn(&str) -> bool) -> Vec<egui::Response> {
    let t = Tokens::get();
    let columns = columns.clamp(1, items.len().max(1));
    // Fewer columns for labels (a translation can be much longer) that would be cut in these.
    let font = egui::FontId::proportional(t.font_body);
    let widths: Vec<f32> = items
        .iter()
        .map(|(label, _)| {
            let translated = solidcraft_ui_text::tr_label(label);
            let text = if translated == "Tangent Chain" { "Tangent chain" } else { translated };
            ui.painter().layout_no_wrap(text.to_string(), font.clone(), t.form_ink).size().x
        })
        .collect();
    let columns = fitting_columns(&widths, t.space_14 / 2.0 + t.space_6 + t.space_14 / 2.0, dimension(ui.available_width()), t.space_8, columns);
    let width = ((dimension(ui.available_width()) - t.space_8 * columns.saturating_sub(1) as f32) / columns as f32).max(0.0);
    let mut responses = Vec::with_capacity(items.len());
    for chunk in items.chunks_mut(columns) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(t.space_8, 0.0);
            for (label, value) in chunk {
                let on = enabled(label);
                responses.push(ui.add_enabled_ui(on, |ui| checkbox_cell(ui, label, value, width)).inner);
            }
        });
    }
    responses
}

fn checkbox_cell(ui: &mut Ui, label: &str, value: &mut bool, width: f32) -> egui::Response {
    let t = Tokens::get();
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, t.form_checkbox_height), egui::Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    let square = super::checks::box_at(ui, egui::pos2(rect.left() + t.space_14 / 2.0, rect.center().y));
    super::checks::paint_box(ui, square, &response, *value, false);
    let translated = solidcraft_ui_text::tr_label(label);
    let text = if translated == "Tangent Chain" { "Tangent chain" } else { translated };
    let text_rect = egui::Rect::from_min_max(egui::pos2((square.right() + t.space_6).min(rect.right()), rect.top()), rect.max);
    paint_text(ui, text_rect, text, egui::FontId::proportional(t.font_body), t.form_ink, false);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *value, translated));
    solidcraft_ui_registry::publish_target_as(&format!("dialog:{label}"), &format!("dialog:checkbox:{label}"), rect);
    response
}

/// Shared expanded options band for feature dialogs.
/// Expanded two-column Options disclosure. Tokens: `section and checkbox_grid tokens`.
pub fn options(ui: &mut Ui, id: &str, items: &mut [(&str, &mut bool)]) {
    section(ui, id, "Options", true, |ui| checkbox_grid(ui, items, 2));
}

/// Entire row is the checkbox hit target, including its label on the left.
/// Full-row target with label left and box right; returns clicked. Tokens: `control_height, control_radius, hover, radius_sm, accent, control_fill/border, on_accent, font_label, text, space_2/3/6/14`.
pub fn checkbox_row(ui: &mut egui::Ui, key: &str, label: &str, on: bool) -> bool {
    let (rect, response) = checkbox_response(ui, label, on, None, ui.available_width());
    solidcraft_ui_registry::publish_target(&format!("sketch_palette:toggle:{key}"), rect);
    response.clicked()
}

/// [`checkbox_row`] whose tooltip is `help`, for an option its label can't explain alone.
pub fn checkbox_row_with_help(ui: &mut egui::Ui, key: &str, label: &str, on: bool, help: &str) -> bool {
    let (rect, response) = checkbox_response(ui, label, on, Some(help), ui.available_width());
    solidcraft_ui_registry::publish_target(&format!("sketch_palette:toggle:{key}"), rect);
    response.clicked()
}

/// A labeled boolean with one accessible click target spanning both columns.
pub fn form_checkbox_with_help(ui: &mut egui::Ui, label: &str, on: bool, help: Option<&str>) -> egui::Response {
    // A wide sibling may expand a scrolling body's content width beyond its visible panel.
    // Keep both the indicator and the accessible hit target inside the visible row.
    let width = ui.available_rect_before_wrap().intersect(ui.clip_rect()).width().max(0.0);
    checkbox_response(ui, label, on, help, width).1
}

fn checkbox_response(ui: &mut egui::Ui, label: &str, on: bool, help: Option<&str>, width: f32) -> (egui::Rect, egui::Response) {
    let t = Tokens::get();
    // A label longer than the row wraps and the row grows: a long translation is read whole.
    let label = solidcraft_ui_text::tr_label(label);
    let text_width = (width - t.space_14 - t.space_6).max(0.0);
    let galley = ui.painter().layout(label.to_owned(), egui::FontId::proportional(t.font_label), t.form_ink, text_width);
    let (rect, response) = ui.allocate_exact_size(vec2(width, t.control_height.max(galley.size().y)), egui::Sense::click());
    let square = super::checks::box_at(ui, egui::pos2(rect.right() - t.space_14 / 2.0, rect.center().y));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, t.control_radius, t.hover);
    }
    super::checks::paint_box(ui, square, &response, on, false);
    let painter = ui
        .painter()
        .with_clip_rect(ui.clip_rect().intersect(egui::Rect::from_min_max(rect.min, egui::pos2(square.left() - t.space_6, rect.bottom()))));
    painter.galley(egui::Align2::LEFT_CENTER.anchor_size(rect.left_center(), galley.size()).min, galley, t.form_ink);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), on, label));
    (rect, response.backing_on_hover_text(help.unwrap_or(label)))
}

/// The host's text for [`text_emphasis`]: the two style names.
pub struct EmphasisLabels<'a> {
    pub bold: &'a str,
    pub italic: &'a str,
}

/// Compact bold/italic toggles for text. Tokens: scope font/control tokens.
/// The glyphs keep the familiar B/I treatment; accessible names are the host's style names.
pub fn text_emphasis(ui: &mut Ui, bold: &mut bool, italic: &mut bool, labels: &EmphasisLabels<'_>) {
    use crate::type_face::RichTextExt as _;
    for (key, text, value, label) in
        [("Bold", egui::RichText::new("B").semibold(), bold, labels.bold), ("Italic", egui::RichText::new("I").italics(), italic, labels.italic)]
    {
        let response = ui.toggle_value(value, text).backing_on_hover_text(label);
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), *value, label));
        solidcraft_ui_registry::publish_target_as(&format!("dialog:{key}"), &format!("dialog:emphasis:{key}"), response.rect);
    }
}

/// A command variant supplied by the panel; the kit only draws and returns its key.
pub struct ToolChoice<'a> {
    pub key: &'a str,
    pub icon: &'a str,
    pub label: &'a str,
    pub enabled: bool,
}

/// Wrapped creation-mode icon choices. Tokens: sketch_mode_*, sketch_accent, control_*, icon, spacing.
/// Wrapped command-variant icons, supplied with enabled state. Tokens: `sketch_mode_size/radius/border/tint, sketch_accent, control_fill/border, icon/fill, space_4/6`.
pub fn tool_choices<'a>(ui: &mut Ui, label: &str, current: &str, choices: &[ToolChoice<'a>]) -> Option<&'a str> {
    let t = Tokens::get();
    let mut start = None;
    ui.label(label);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(t.space_4, t.space_4);
        for choice in choices {
            let on = choice.key == current;
            let enabled = choice.enabled;
            let fill = if on { t.control_fill.lerp_to_gamma(t.sketch_accent, t.sketch_mode_tint) } else { t.control_fill };
            let response = ui.add_enabled(
                enabled,
                egui::Button::new("")
                    .fill(fill)
                    .stroke(if on { egui::Stroke::new(t.sketch_mode_border, t.sketch_accent) } else { t.control_border_stroke(t.control_border) })
                    .corner_radius(t.sketch_mode_radius)
                    .min_size(vec2(t.sketch_mode_size, t.sketch_mode_size)),
            );
            crate::icons::paint_icon(ui.painter(), response.rect.shrink(t.space_6), choice.icon, f32::from(t.icon.a()) / 255.0);
            t.button_bevel(ui, &response, on);
            solidcraft_ui_registry::publish_target(&format!("sketch_palette:feature:{}", choice.key), response.rect);
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, choice.label));
            if response.backing_on_hover_text(choice.label).clicked() && enabled {
                start = Some(choice.key);
            }
        }
    });
    start
}

/// Independent selected icon action, used for pattern direction/centering.
/// Tokens: control_height, space_3/4/24, icon/fill, accent; inherited control surface tokens.
pub fn toggle_icon(ui: &mut Ui, row: &str, label: &str, selected: &mut bool, icon: &str) -> egui::Response {
    // Tab moves between value fields; Enter after a value edit applies the dialog.
    let t = Tokens::get();
    let response =
        ui.add(egui::Button::new("").selected(*selected).min_size(vec2(t.space_24 + t.space_4, t.control_height)).sense(egui::Sense::CLICK));
    crate::icons::paint_icon(ui.painter(), response.rect.shrink(t.space_3), icon, f32::from(t.icon.a()) / 255.0);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *selected, solidcraft_ui_text::tr_label(label)));
    t.button_bevel(ui, &response, *selected);
    solidcraft_ui_registry::publish_handle(&format!("dialog:{row}:{label}"), response.rect.center());
    if response.clone().backing_on_hover_text(solidcraft_ui_text::tr_label(label)).clicked() {
        *selected = !*selected;
    }
    solidcraft_ui_registry::publish_rect(&format!("dialog:{row}:{label}"), response.rect);
    response
}

#[cfg(test)]
#[path = "choice_tests.rs"]
mod tests;

/// Selectable list item retaining checked state and full text as an accessible label.
/// Tokens: control_height and scope selection/control/font tokens.
pub fn list_picker(ui: &mut Ui, key: &str, text: &str, selected: bool) -> egui::Response {
    let response =
        ui.add_sized(egui::vec2(super::metrics::dimension(ui.available_width()), super::row_height()), egui::Button::selectable(selected, text));
    solidcraft_ui_registry::publish_target(&format!("dialog:list:{key}"), response.rect);
    response
}

/// A line of results that can be chosen: laid out as [`super::Text::Report`], so it stands among
/// the lines that can only be read, with the selection fill behind it once chosen or pointed at.
/// Its text can be marked and copied as theirs can: a drag marks it, a click chooses the line.
/// The fill reaches into the card's margin and the gaps between lines, so nothing moves for it.
/// Tokens: font_label, form_ink, space_3/6, radius_md, selected_bg, nav_hover, form_primary.
pub fn line_picker(ui: &mut Ui, key: &str, text: &str, selected: bool) -> egui::Response {
    let t = Tokens::get();
    let width = super::metrics::dimension(ui.available_width());
    let galley = ui.painter().layout(text.to_owned(), egui::FontId::proportional(t.font_label), t.form_ink, width);
    let (id, line) = ui.allocate_space(vec2(width, galley.size().y));
    let back = line.expand2(vec2(t.space_6, t.space_3));
    // As a label's text: on a touch screen a drag scrolls the panel.
    let sense = if ui.input(egui::InputState::has_touch_screen) { egui::Sense::click() } else { egui::Sense::click_and_drag() };
    let response = ui.interact(back, id, sense);
    if selected {
        // As a chosen table row: the fill with the accent bar at its start.
        ui.painter().add(super::CardSurface(t).selection(back, response.hovered()));
        let bar = egui::Rect::from_min_max(back.min, egui::pos2(back.left() + t.space_3, back.bottom()));
        ui.painter().with_clip_rect(ui.clip_rect().intersect(bar)).rect_filled(back, t.radius_md, t.form_primary);
    } else if response.hovered() {
        ui.painter().rect_filled(back, t.radius_md, t.nav_hover);
    }
    if response.has_focus() {
        ui.painter().add(super::CardSurface(t).focus(back, t.radius_md));
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, text));
    egui::text_selection::LabelSelectionState::label_text_selection(ui, &response, line.min, galley, t.form_ink, egui::Stroke::NONE);
    solidcraft_ui_registry::publish_target(&format!("dialog:list:{key}"), response.rect);
    response
}

/// Intrinsic-width selection chip for horizontal lists, sharing list-picker styling.
pub fn choice_chip(ui: &mut Ui, key: &str, text: &str, selected: bool) -> egui::Response {
    super::settings_search::note_unlabelled(ui, &[text]);
    if super::settings_search::querying(ui) && !super::settings_search::visible(ui, &[text]) {
        return super::settings_search::hidden_response(ui);
    }
    let t = Tokens::get();
    if super::settings_page_active(ui) {
        let font = if selected { crate::type_face::semibold(t.font_small) } else { egui::FontId::proportional(t.font_small) };
        let width = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), t.form_ink).size().x + t.space_16;
        let response = ui.add_sized(
            vec2(width.min(dimension(ui.max_rect().width())), t.space_24 - t.space_2),
            egui::Button::selectable(selected, egui::RichText::new(text).font(font).color(if selected { t.selected_ink } else { t.form_ink }))
                .fill(if selected { t.selected_bg } else { t.control_fill })
                .stroke(egui::Stroke::new(1.0, if selected { t.form_primary } else { t.control_border }))
                .corner_radius(t.radius_xl),
        );
        super::settings_search::remember(ui, text, response.rect);
        super::settings_search::follow(ui, text, response.rect);
        solidcraft_ui_registry::publish_target(&format!("dialog:list:{key}"), response.rect);
        return response;
    }
    if super::layout::in_catalog(ui) {
        let accent = solidcraft_theme::TabAccent::current(ui.ctx());
        let width = ui.painter().layout_no_wrap(text.to_string(), crate::type_face::semibold(t.font_small), t.form_ink).size().x + t.space_16;
        let (rect, response) = ui.allocate_exact_size(vec2(width, t.space_16 + t.space_4), egui::Sense::click());
        ui.painter().rect_filled(rect, t.radius_xl, if selected { accent.soft } else { t.control_fill });
        paint_text(
            ui,
            rect.shrink2(vec2(t.space_8, 0.0)),
            text,
            if selected { crate::type_face::semibold(t.font_small) } else { egui::FontId::proportional(t.font_small) },
            if selected { accent.ink } else { t.form_ink },
            false,
        );
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, text));
        solidcraft_ui_registry::publish_target(&format!("dialog:list:{key}"), rect);
        return response;
    }
    let width = (ui.painter().layout_no_wrap(text.to_owned(), crate::type_face::semibold(t.font_label), t.text).size().x + t.space_24)
        .clamp(t.control_height * 2.0, t.form_card_width);
    let response = ui.add_sized(vec2(width, super::row_height()), egui::Button::selectable(selected, text).truncate());
    solidcraft_ui_registry::publish_target(&format!("dialog:list:{key}"), response.rect);
    response
}

/// Package raster options: partial artwork stays in a dropdown; complete artwork gets a
/// searchable grid. The host owns decoded textures and const values. Chrome uses control,
/// hover, selected and typography tokens; the artwork itself is never tinted.
pub struct SwatchPicker<'a> {
    pub titles: &'a [String],
    pub textures: &'a [Option<egui::load::SizedTexture>],
    pub choose: &'a str,
    pub search_hint: &'a str,
    /// Show a larger picture of the highlighted (else the chosen) option above the list.
    pub preview: bool,
}

pub fn swatch_picker(ui: &mut Ui, id: &str, chosen: &mut Option<usize>, options: SwatchPicker<'_>) -> egui::Response {
    let SwatchPicker { titles, textures, choose, search_hint, preview } = options;
    let t = Tokens::get();
    let current = chosen.and_then(|index| titles.get(index)).map_or(choose, String::as_str);
    let grid = !titles.is_empty() && titles.len() == textures.len() && textures.iter().all(Option::is_some);
    let query_id = ui.make_persistent_id(("swatch_query", id));
    super::dropdown_menu_with_close_behavior(ui, id, current, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        if grid {
            ui.set_min_width(t.form_card_width);
        }
        let mut query = ui.data_mut(|data| data.get_temp::<String>(query_id).unwrap_or_default());
        if grid {
            let response = super::text_field_reserving(ui, &mut query, search_hint, 0.0).1;
            solidcraft_ui_registry::publish_target(&format!("swatch:{id}:search"), response.rect);
            ui.data_mut(|data| data.insert_temp(query_id, query.clone()));
        }
        let hover_id = ui.make_persistent_id(("swatch_hover", id));
        // While a search narrows the list the large picture gives way, so the matching tiles sit
        // right under the search box instead of below the popup's fold (#23596).
        if preview && query.is_empty() {
            // The highlighted option of the last frame, else the chosen one. The area is reserved
            // whether or not a picture shows, so the tiles never move under the pointer.
            let shown = ui.data(|data| data.get_temp::<usize>(hover_id)).or(*chosen);
            let side = t.control_height * 6.0;
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width().max(side), side), egui::Sense::hover());
            if let Some(texture) = shown.and_then(|index| textures.get(index).copied().flatten()) {
                let scale = (side / texture.size.x).min(side / texture.size.y);
                let picture = egui::Rect::from_center_size(area.center(), texture.size * scale);
                egui::Image::new(texture).paint_at(ui, picture);
            }
            solidcraft_ui_registry::publish_rect(&format!("swatch:{id}:preview"), area);
        }
        let mut hovered = None;
        let query = query.to_lowercase();
        let visible: Vec<_> = titles.iter().enumerate().filter(|(_, title)| !grid || title.to_lowercase().contains(&query)).collect();
        let side = if grid { t.control_height * 2.0 } else { t.control_height };
        // Grid tiles share the row's width, so a label gets the room there is (#23596).
        let gap = ui.spacing().item_spacing.x;
        let narrowest = side + t.space_16;
        let columns = if grid { ((ui.available_width() + gap) / (narrowest + gap)).floor().clamp(1.0, 8.0) as usize } else { 1 };
        let width = ((ui.available_width() + gap) / columns as f32 - gap).floor().max(narrowest);
        let label_font = egui::FontId::proportional(t.font_small);
        let label_row = ui.fonts_mut(|fonts| fonts.row_height(&label_font));
        for row in visible.chunks(columns.max(1)) {
            ui.horizontal(|ui| {
                for (index, title) in row {
                    let texture = textures.get(*index).copied().flatten();
                    // Two lines of label under a grid tile.
                    let label = (2.0 * label_row + t.space_4).max(t.control_height);
                    let size = if grid { vec2(width, side + label + t.space_8) } else { vec2(ui.available_width(), side + t.space_8) };
                    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                    let selected = *chosen == Some(*index);
                    if response.hovered() {
                        hovered = Some(*index);
                    }
                    let fill = if selected {
                        t.selected_bg
                    } else if response.hovered() {
                        t.hover
                    } else {
                        t.control_fill
                    };
                    ui.painter().rect(rect, t.control_radius, fill, t.control_border_stroke(t.control_border), egui::StrokeKind::Inside);
                    let tile = if grid {
                        egui::Rect::from_min_size(egui::pos2(rect.center().x - side / 2.0, rect.top() + t.space_4), vec2(side, side))
                    } else {
                        egui::Rect::from_min_size(rect.min + vec2(t.space_4, t.space_4), vec2(side, side))
                    };
                    if let Some(texture) = texture {
                        let scale = (side / texture.size.x).min(side / texture.size.y);
                        let artwork = egui::Rect::from_center_size(tile.center(), texture.size * scale);
                        egui::Image::new(texture).paint_at(ui, artwork);
                        solidcraft_ui_registry::publish_rect(&format!("swatch:{id}:tile:{index}"), tile);
                    }
                    let text_rect = if grid {
                        egui::Rect::from_min_max(egui::pos2(rect.left() + t.space_4, tile.bottom()), rect.max - vec2(t.space_4, 0.0))
                    } else {
                        egui::Rect::from_min_max(egui::pos2(tile.right() + t.space_8, rect.top()), rect.max - vec2(t.space_4, 0.0))
                    };
                    let ink = if selected { t.selected_ink } else { t.form_ink };
                    if grid {
                        super::text::paint_two_lines(ui, text_rect.shrink2(vec2(0.0, t.space_2)), title, label_font.clone(), ink);
                    } else {
                        paint_text(ui, text_rect, title, label_font.clone(), ink, false);
                    }
                    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, title.as_str()));
                    solidcraft_ui_registry::publish_target(&format!("swatch:{id}:option:{index}"), response.rect);
                    let response = response.backing_on_hover_text(title.as_str());
                    if response.clicked() {
                        *chosen = Some(*index);
                        ui.close();
                    }
                }
            });
        }
        if preview {
            ui.data_mut(|data| match hovered {
                Some(index) => {
                    data.insert_temp(hover_id, index);
                }
                None => {
                    data.remove::<usize>(hover_id);
                }
            });
        }
    })
}

/// An independently indexed toolbar visibility chip using the standard icon segments.
pub fn settings_tab_chip(ui: &mut Ui, key: &str, text: &str, icon: &str, on: bool) -> bool {
    let t = Tokens::get();
    let width = (super::ContentWidth::name(ui, text) + t.space_16 + t.space_14 + t.space_6 + t.space_4).min(dimension(ui.available_width()));
    ui.allocate_ui_with_layout(vec2(width, t.control_height), egui::Layout::top_down(egui::Align::Min), |ui| {
        super::settings_form(ui, 0.0, |ui| {
            super::row(ui, text, |ui| {
                let target = format!("prefs:toolbar_tab:{key}");
                segmented(
                    ui,
                    &mut 0,
                    &[text],
                    Segments { states: &[on], icons: &[icon], targets: &[&target], compact: true, intrinsic: true, ..Default::default() },
                )
            })
        })
    })
    .inner
}

/// Thumbnail variant of the shared selection chip. No document or render-job ownership.
#[derive(Default)]
pub struct ThumbnailChoice {
    pub texture: Option<egui::TextureId>,
    pub selected: bool,
    pub modified: bool,
    pub progress: Option<f32>,
}

pub fn thumbnail_choice(ui: &mut Ui, key: &str, text: &str, state: ThumbnailChoice) -> egui::Response {
    let t = Tokens::get();
    let thumb_size = vec2(t.control_height + t.space_24, t.control_height + t.space_2);
    let height = thumb_size.y + t.space_8;
    let font = crate::type_face::semibold(t.font_small);
    let width = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), t.form_ink).size().x.min(t.form_label_width * 2.0)
        + thumb_size.x
        + t.space_8
        + t.space_14;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), egui::Sense::click());
    let accent = solidcraft_theme::TabAccent::current(ui.ctx());
    let ink = if state.selected { accent.ink } else { t.form_ink };
    ui.painter().rect(
        rect,
        t.control_radius,
        if state.selected {
            accent.soft
        } else if response.hovered() {
            t.hover
        } else {
            t.control_fill
        },
        egui::Stroke::new(if state.selected { 1.5 } else { 1.0 }, if state.selected { accent.ink } else { t.control_border }),
        egui::StrokeKind::Inside,
    );
    let thumb = egui::Rect::from_min_size(rect.min + vec2(t.space_4, t.space_4), thumb_size);
    ui.painter().rect_filled(thumb, t.radius_sm, t.dialog_footer);
    if let Some(texture) = state.texture {
        egui::Image::new((texture, thumb.size())).corner_radius(t.radius_sm).paint_at(ui, thumb);
    } else {
        // Deterministic placeholder while loading, or when a worker is unavailable.
        ui.painter().hline(thumb.shrink(t.space_8).x_range(), thumb.center().y, t.control_border_stroke(t.control_border));
    }
    super::text::paint_text(
        ui,
        egui::Rect::from_min_max(egui::pos2(thumb.right() + t.space_8, rect.top()), rect.max - vec2(t.space_10, 0.0)),
        text,
        font,
        ink,
        false,
    );
    if state.modified {
        let dot = egui::pos2(rect.right() - t.space_6, rect.top() + t.space_6);
        ui.painter().circle_filled(dot, t.space_3, t.warning);
        solidcraft_ui_registry::publish_rect(&format!("dialog:list:{key}:modified"), egui::Rect::from_center_size(dot, vec2(t.space_6, t.space_6)));
    }
    if let Some(progress) = state.progress {
        let center = thumb.center();
        let radius = t.space_8;
        ui.painter().circle_filled(center, radius + t.space_3, t.dialog_body);
        ui.painter().circle_stroke(center, radius, egui::Stroke::new(t.space_2, t.control_border));
        let fraction = if progress.is_finite() { progress.clamp(0.0, 1.0) } else { 0.0 };
        let points: Vec<_> = (0..=32)
            .map(|i| {
                let angle = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * fraction.max(0.03) * i as f32 / 32.0;
                center + radius * vec2(angle.cos(), angle.sin())
            })
            .collect();
        ui.painter().add(egui::Shape::line(points, egui::Stroke::new(t.space_2, accent.ink)));
        solidcraft_ui_registry::publish_rect(&format!("dialog:list:{key}:progress"), thumb);
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), state.selected, text));
    solidcraft_ui_registry::publish_target(&format!("dialog:list:{key}"), response.rect);
    response.backing_on_hover_text(text)
}

/// Dashed add variant for thumbnail strips, sharing control tokens and button semantics.
pub fn add_choice(ui: &mut Ui, label: &str) -> egui::Response {
    let t = Tokens::get();
    let side = t.control_height + t.space_8;
    let (rect, response) = ui.allocate_exact_size(vec2(side, side), egui::Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, t.control_radius, t.hover);
    }
    let r = rect.shrink(t.space_2);
    let mut outline = super::preferences::rounded_perimeter(r, f32::from(t.control_radius));
    if let Some(first) = outline.first().copied() {
        outline.push(first);
    }
    ui.painter().add(egui::Shape::dashed_line(&outline, egui::Stroke::new(1.0, t.control_border), t.space_3, t.space_3));
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "+", egui::FontId::proportional(t.font_subtitle), t.form_dim);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    response.backing_on_hover_text(label)
}

/// A reusable draggable document-colour sample; caller supplies the existing domain payload.
/// Tokens: control_height/radius, border, accent, hover.
pub fn color_swatch<T: Send + Sync + 'static>(
    ui: &mut Ui,
    id: egui::Id,
    color: egui::Color32,
    selected: bool,
    tip: &str,
    payload: T,
) -> egui::Response {
    let t = solidcraft_theme::Tokens::get();
    let response = ui
        .dnd_drag_source(id, payload, |ui| {
            let side = t.control_height + t.space_6;
            let (allocation, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
            let rect = allocation.shrink(t.space_2);
            if selected {
                ui.painter().rect_stroke(allocation, t.radius_lg, egui::Stroke::new(t.space_2, t.form_primary), egui::StrokeKind::Inside);
            }
            ui.painter().rect_filled(rect, t.control_radius, t.control_fill);
            if color.a() < u8::MAX {
                let tile = rect.width() / 6.0;
                for y in 0..6 {
                    for x in 0..6 {
                        if (x + y) % 2 == 0 {
                            ui.painter().rect_filled(
                                egui::Rect::from_min_size(rect.min + vec2(x as f32 * tile, y as f32 * tile), vec2(tile, tile)),
                                0.0,
                                t.border,
                            );
                        }
                    }
                }
            }
            ui.painter().rect(rect, t.control_radius, color, t.control_border_stroke(t.border), egui::StrokeKind::Inside);
        })
        .response;
    let response = ui.interact(response.rect, id.with("click"), egui::Sense::click()).backing_on_hover_text(tip);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    response
}

/// Wrapped samples with common token spacing. Keeps native drag-and-drop payloads intact.
pub fn swatch_grid<T>(ui: &mut Ui, values: &[T], mut each: impl FnMut(&mut Ui, &T)) {
    let t = Tokens::get();
    let columns = ((super::metrics::dimension(ui.available_width()) + t.space_2) / (t.control_height + t.space_8)).floor().clamp(1.0, 64.0) as usize;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(t.space_2, t.space_2);
        for row in values.chunks(columns.max(1)) {
            ui.horizontal(|ui| {
                for value in row {
                    each(ui, value);
                }
            });
        }
    });
}

/// `count` samples in rows as even as they go, each row in the middle of the width; `each` draws
/// the sample of a place.
pub fn centred_swatch_grid(ui: &mut Ui, count: usize, mut each: impl FnMut(&mut Ui, usize)) {
    let t = Tokens::get();
    let width = super::metrics::dimension(ui.available_width());
    let (side, gap) = (t.control_height + t.space_6, t.space_2);
    let fit = ((width + gap) / (side + gap)).floor().clamp(1.0, 64.0) as usize;
    let columns = count.div_ceil(count.div_ceil(fit).max(1)).max(1);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(gap, gap);
        for from in (0..count).step_by(columns) {
            let row = from..(from + columns).min(count);
            let used = row.len() as f32 * (side + gap) - gap;
            ui.horizontal(|ui| {
                // (the spacing after it is the gap every item has)
                ui.add_space(((width - used) / 2.0).max(0.0));
                for place in row {
                    each(ui, place);
                }
            });
        }
    });
}

/// A completion/suggestion entry; text and detail are application-supplied data.
pub struct PopupOption<'a> {
    pub text: &'a str,
    pub detail: &'a str,
    pub kind: &'a str,
    pub color: egui::Color32,
}

/// Rows a completion list shows before it scrolls.
const POPUP_LIST_ROWS: usize = 8;

/// Content width for a suggestion list, including a bound for the frame's margins.
pub(super) fn suggestion_width(anchor: f32, minimum: f32, content: f32, screen: f32, chrome: f32) -> f32 {
    anchor.max(minimum).max(content).min((screen - chrome).max(0.0))
}

/// Focus-neutral suggestion popup. The owner handles navigation and completion semantics;
/// `selected` is the highlighted row, or `None` when no row is picked yet (#3663). Its rows
/// take no focus, and where they were drawn is kept under `id.with("rows")`, so an owner can
/// act on a press before the click lands (#3257).
/// Tokens: space_2, form_label_width, control_height, text_dim, scope control/font tokens.
pub fn popup_list(
    ctx: &egui::Context,
    id: egui::Id,
    anchor: egui::Rect,
    selected: Option<usize>,
    options: &[PopupOption<'_>],
    hint: &str,
) -> Option<usize> {
    popup_list_with_icons(ctx, id, anchor, selected, options, hint, &[])
}

/// The same focus-neutral popup with optional kit icons aligned to its rows.
pub fn popup_list_with_icons(
    ctx: &egui::Context,
    id: egui::Id,
    anchor: egui::Rect,
    selected: Option<usize>,
    options: &[PopupOption<'_>],
    hint: &str,
    icons: &[&str],
) -> Option<usize> {
    let t = solidcraft_theme::Tokens::get();
    let inset = if icons.iter().any(|icon| !icon.is_empty()) { t.font_body + t.space_4 } else { 0.0 };
    let mut chosen = None;
    let mut rows = Vec::with_capacity(options.len());
    // Fit the longest suggestion, including its kind and any scrollbar. Use the
    // screen rather than a fixed multiple of the form width as the upper bound.
    let mono = egui::FontId::monospace(t.font_body);
    let kind_font = egui::FontId::proportional(t.font_small);
    let content_w = options
        .iter()
        .map(|option| {
            let text_w = ctx.fonts_mut(|fonts| fonts.layout_no_wrap(option.text.to_owned(), mono.clone(), option.color)).size().x;
            let kind = solidcraft_ui_text::tr_label(option.kind);
            let kind_w = ctx.fonts_mut(|fonts| fonts.layout_no_wrap(kind.to_owned(), kind_font.clone(), t.form_dim)).size().x;
            inset + text_w.ceil() + kind_w.ceil() + t.space_8 * 3.0
        })
        .fold(0.0_f32, f32::max);
    let scrolls = options.len() > POPUP_LIST_ROWS;
    let style = ctx.global_style();
    let frame = Container::popup_frame(&style)
        .fill(t.control_fill)
        .stroke(t.primary_border(t.dialog_border))
        .corner_radius(t.radius_lg)
        .inner_margin(t.space_4);
    let scrollbar = if scrolls { style.spacing.scroll.allocated_width() } else { 0.0 };
    let screen = ctx.content_rect().shrink(t.space_4);
    let chrome = frame.total_margin().sum().x;
    let width = suggestion_width(anchor.width(), t.form_card_width - t.space_16 * 2.0 - t.space_2, content_w + scrollbar, screen.width(), chrome);
    let left = anchor.left().min((screen.right() - width - chrome).max(screen.left())).max(screen.left());
    let popup = Container::new(ctx, Surface::Popup).area(id);
    let area = popup.order(egui::Order::Tooltip).fixed_pos(egui::pos2(left, anchor.bottom() + t.space_2)).show(ctx, |ui| {
        Container::show_backing(ui, frame, |ui| {
            super::scope(ui, |ui| {
                ui.set_width(width);
                // A long list (every parameter, #9246) scrolls past its first rows and keeps
                // the chosen row in view.
                let followed = id.with("followed");
                let follow = scrolls && selected.is_some() && ctx.data(|d| d.get_temp::<Option<usize>>(followed)) != Some(selected);
                ctx.data_mut(|d| d.insert_temp(followed, selected));
                let scroll = egui::ScrollArea::vertical()
                    .id_salt(id.with("scroll"))
                    .max_height(t.control_height * POPUP_LIST_ROWS as f32)
                    .auto_shrink([false, true])
                    .vscroll(scrolls);
                scroll.show(ui, |ui| {
                    for (index, option) in options.iter().enumerate() {
                        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), t.control_height), egui::Sense::CLICK);
                        if follow && selected == Some(index) {
                            ui.scroll_to_rect_animation(rect, None, egui::style::ScrollAnimation::none());
                        }
                        // A row scrolled out of view is not under the pointer.
                        rows.push(if ui.is_rect_visible(rect) { rect.intersect(ui.clip_rect()) } else { egui::Rect::NOTHING });
                        let picked = selected == Some(index);
                        if picked || response.hovered() {
                            ui.painter().rect_filled(rect, t.control_radius, if picked { t.selected_bg } else { t.hover });
                        }
                        let mut inner = rect.shrink2(vec2(t.space_8, 0.0));
                        if let Some(icon) = icons.get(index).filter(|id| !id.is_empty()) {
                            let center = inner.left_center() + vec2(t.font_body * 0.5, 0.0);
                            let icon_rect = egui::Rect::from_center_size(center, egui::Vec2::splat(t.font_body));
                            crate::icons::paint_icon(ui.painter(), icon_rect, icon, f32::from(t.icon.a()) / 255.0);
                        }
                        inner.min.x = (inner.min.x + inset).min(inner.max.x);
                        let kind = solidcraft_ui_text::tr_label(option.kind);
                        let kind_width = ui.fonts_mut(|fonts| fonts.layout_no_wrap(kind.to_owned(), kind_font.clone(), t.form_dim)).size().x.ceil();
                        let text_rect = egui::Rect::from_min_max(
                            inner.min,
                            egui::pos2((inner.right() - kind_width - t.space_8).max(inner.left()), inner.bottom()),
                        );
                        // When even the screen cannot fit the full name, preserve its
                        // distinguishing suffix as well as its prefix.
                        super::text::paint_text_aligned(
                            ui,
                            text_rect,
                            option.text,
                            mono.clone(),
                            if picked { crate::layout::ink_on(&t, t.selected_bg, t.form_primary, 4.5) } else { option.color },
                            false,
                            true,
                        );
                        ui.painter().text(inner.right_center(), egui::Align2::RIGHT_CENTER, kind, kind_font.clone(), t.form_dim);
                        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), picked, option.text));
                        // Tip the full name first: long identifiers still clip inside a capped popup.
                        let tip = if option.detail.is_empty() { option.text.to_owned() } else { format!("{}\n{}", option.text, option.detail) };
                        let response = response.backing_on_hover_text(tip);
                        solidcraft_ui_registry::publish_handle(&format!("dialog:suggestion:{index}"), response.rect.center());
                        if response.clicked() {
                            chosen = Some(index);
                        }
                    }
                });
                super::divider(ui, "completion_detail");
                if let Some(option) = selected.and_then(|index| options.get(index)) {
                    super::text(ui, option.detail, super::Text::Note("completion_detail"));
                }
                super::text(ui, hint, super::Text::Note("completion_hint"));
            })
        });
    });
    solidcraft_ui_registry::publish_rect("dialog:suggestions", area.response.rect);
    ctx.data_mut(|d| d.insert_temp(id.with("rows"), rows));
    chosen
}

/// Draggable library thumbnail, wide enough to tell similar colours apart, retaining the caller's
/// distinct payload type. Tokens: space_16, radius_sm, border.
pub fn color_thumbnail<T: Send + Sync + 'static>(ui: &mut Ui, id: egui::Id, color: egui::Color32, tip: &str, payload: T) -> egui::Response {
    let t = Tokens::get();
    ui.dnd_drag_source(id, payload, |ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(t.space_16 * 2.0, super::row_height() - t.space_2), egui::Sense::hover());
        ui.painter().rect(rect, t.radius_sm, color, t.control_border_stroke(t.border), egui::StrokeKind::Inside);
    })
    .response
    .backing_on_hover_text(tip)
}
