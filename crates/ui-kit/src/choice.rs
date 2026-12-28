//! Choice elements for dense cards; see `docs/ui-kit.md` for tokens and usage.
use super::{
    layout::{label, section},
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
    let (rect, response) = ui.allocate_exact_size(vec2(width, t.control_height), egui::Sense::click());
    let square = super::checks::box_at(ui, egui::pos2(rect.right() - t.space_14 / 2.0, rect.center().y));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, t.control_radius, t.hover);
    }
    super::checks::paint_box(ui, square, &response, on, false);
    let label = solidcraft_ui_text::tr_label(label);
    let painter = ui
        .painter()
        .with_clip_rect(ui.clip_rect().intersect(egui::Rect::from_min_max(rect.min, egui::pos2(square.left() - t.space_6, rect.bottom()))));
    painter.text(rect.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(t.font_label), t.form_ink);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), on, label));
    (rect, response.backing_on_hover_text(help.unwrap_or(label)))
}

/// The host's text for [`text_emphasis`]: the two style names, and why Bold is off.
pub struct EmphasisLabels<'a> {
    pub bold: &'a str,
    pub italic: &'a str,
    pub no_bold: &'a str,
}

/// Compact bold/italic toggles for text. Tokens: scope font/control tokens.
/// The glyphs keep the familiar B/I treatment; accessible names are the host's style names.
pub fn text_emphasis(ui: &mut Ui, bold: &mut bool, italic: &mut bool, bold_enabled: bool, labels: &EmphasisLabels<'_>) {
    use crate::type_face::RichTextExt as _;
    for (key, text, value, label, enabled) in [
        ("Bold", egui::RichText::new("B").semibold(), bold, labels.bold, bold_enabled),
        ("Italic", egui::RichText::new("I").italics(), italic, labels.italic, true),
    ] {
        if !enabled {
            *value = false;
        }
        let mut response = ui.add_enabled_ui(enabled, |ui| ui.toggle_value(value, text).backing_on_hover_text(label)).inner;
        if !enabled {
            response = response.backing_on_disabled_hover_text(labels.no_bold);
        }
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled() && enabled, *value, label));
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
    ctx.data_mut(|d| {
        d.insert_temp(id.with("rows"), rows);
        d.insert_temp(id.with("area_rect"), area.response.rect);
    });
    chosen
}

#[derive(Clone, Debug)]
struct PopupListState {
    editor: egui::Id,
    popup: egui::Id,
    frame: u64,
    text: String,
    count: usize,
    selected: usize,
    armed: bool,
    accept: bool,
    dismissed: bool,
    rows: Vec<egui::Rect>,
    area_rect: egui::Rect,
}

type PopupListStore = std::collections::HashMap<egui::Id, PopupListState>;

fn popup_store_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("sc_kit_popup_list_store", ctx.viewport_id()))
}

fn popup_state_is_live(state: &PopupListState, frame: u64) -> bool {
    state.count > 0 && !state.dismissed && state.frame.saturating_add(1) >= frame
}

/// Focus-safe, keyboard- and mouse-navigable autocomplete popup controller built on
/// [`popup_list_with_icons`].
///
/// Preserves independent state per `(viewport_id, editor_id)` so multiple search inputs on the
/// same page never collide, captures pointer presses on suggestion rows before `TextEdit` focus
/// loss tears down the popup (`#3257`), retains focus while dragging the popup's own scrollbar,
/// yields `Escape` popup dismissal before closing enclosing dialogs, guards against same-frame
/// text mutations and empty/zero-count option lists, and never nests `egui::Context` locks.
pub struct PopupList<'a> {
    popup_id: egui::Id,
    anchor: egui::Rect,
    current_text: &'a str,
    options: &'a [PopupOption<'a>],
    icons: &'a [&'a str],
    hint: &'a str,
    start_armed: bool,
    editor_id: Option<egui::Id>,
}

impl<'a> PopupList<'a> {
    pub fn new(popup_id: egui::Id, anchor: egui::Rect, current_text: &'a str, options: &'a [PopupOption<'a>]) -> Self {
        Self {
            popup_id,
            anchor,
            current_text,
            options,
            icons: &[],
            hint: "",
            start_armed: false,
            editor_id: None,
        }
    }

    /// Optional kit icon names aligned with `options`.
    pub fn icons(mut self, icons: &'a [&'a str]) -> Self {
        self.icons = icons;
        self
    }

    /// Footer navigation hint shown beneath the list; empty falls back to the standard hint.
    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = hint;
        self
    }

    /// Whether a newly opened popup starts with the first row armed for immediate `Enter`/`Tab`.
    /// Defaults to `false` so plain `Enter` passes through until the user presses an arrow key.
    pub fn start_armed(mut self, start_armed: bool) -> Self {
        self.start_armed = start_armed;
        self
    }

    /// Override the owning editor's [`egui::Id`] when `response.id` is a wrapper.
    pub fn editor_id(mut self, editor_id: egui::Id) -> Self {
        self.editor_id = Some(editor_id);
        self
    }

    /// Whether any [`PopupList`] in the active viewport is currently live and visible.
    pub fn is_open(ctx: &egui::Context) -> bool {
        let frame = ctx.cumulative_frame_nr();
        let key = popup_store_id(ctx);
        ctx.data(|d| d.get_temp::<PopupListStore>(key).is_some_and(|store| store.values().any(|p| popup_state_is_live(p, frame))))
    }

    /// Whether the [`PopupList`] owned by `editor_id` in the active viewport is currently open.
    pub fn is_open_for(ctx: &egui::Context, editor_id: egui::Id) -> bool {
        let frame = ctx.cumulative_frame_nr();
        let key = popup_store_id(ctx);
        ctx.data(|d| d.get_temp::<PopupListStore>(key).is_some_and(|store| store.get(&editor_id).is_some_and(|p| popup_state_is_live(p, frame))))
    }

    /// Dismiss an open suggestion popup on unmodified `Escape` before an enclosing dialog cancels.
    /// Strips `Escape` from both `input.events` and `input.raw.events` and returns focus to the
    /// owning editor. Returns `true` when `Escape` was owned by an open popup.
    pub fn dismiss_on_escape(ctx: &egui::Context) -> bool {
        let frame = ctx.cumulative_frame_nr();
        let key = popup_store_id(ctx);
        let focused = ctx.memory(|m| m.focused());
        let candidates: Vec<egui::Id> = ctx.data(|d| {
            d.get_temp::<PopupListStore>(key)
                .map(|store| store.values().filter(|p| popup_state_is_live(p, frame)).map(|p| p.editor).collect())
                .unwrap_or_default()
        });
        if candidates.is_empty() {
            return false;
        }
        let target = focused
            .filter(|f| candidates.contains(f))
            .or_else(|| ctx.memory(|m| candidates.iter().copied().find(|&id| m.had_focus_last_frame(id))))
            .unwrap_or(candidates[0]);
        Self::dismiss_on_escape_for(ctx, target)
    }

    fn dismiss_on_escape_for(ctx: &egui::Context, editor_id: egui::Id) -> bool {
        let frame = ctx.cumulative_frame_nr();
        let key = popup_store_id(ctx);
        let live = ctx.data(|d| {
            d.get_temp::<PopupListStore>(key).is_some_and(|store| store.get(&editor_id).is_some_and(|p| popup_state_is_live(p, frame)))
        });
        if !live {
            return false;
        }
        let esc_pressed = ctx.input(|i| {
            i.raw.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Key { key: egui::Key::Escape, pressed: true, modifiers, .. }
                        if modifiers.matches_logically(egui::Modifiers::NONE)
                )
            })
        });
        if !esc_pressed {
            return false;
        }
        ctx.input_mut(|input| {
            let keep = |event: &egui::Event| {
                !matches!(
                    event,
                    egui::Event::Key { key: egui::Key::Escape, modifiers, .. }
                        if modifiers.matches_logically(egui::Modifiers::NONE)
                )
            };
            input.events.retain(keep);
            input.raw.events.retain(keep);
        });
        ctx.data_mut(|d| {
            if let Some(popup) = d.get_temp_mut_or_default::<PopupListStore>(key).get_mut(&editor_id) {
                popup.dismissed = true;
                popup.armed = false;
                popup.accept = false;
                popup.rows.clear();
                popup.area_rect = egui::Rect::NOTHING;
            }
        });
        ctx.memory_mut(|m| {
            m.move_focus(egui::FocusDirection::None);
            m.request_focus(editor_id);
        });
        true
    }

    /// Dismiss the suggestion popup immediately after a commit so an emptied focused input does
    /// not reopen the dropdown over results. Typing, clicking the input, switching modes
    /// ([`Self::clear_dismissed`]), or pressing `ArrowDown`/`ArrowUp` reopens it cleanly.
    pub fn dismiss_after_commit(ctx: &egui::Context, editor_id: egui::Id, popup_id: egui::Id, post_commit_text: &str) {
        // Read frame & viewport strictly outside `ctx.data_mut` to prevent nested lock panics.
        let frame = ctx.cumulative_frame_nr();
        let key = popup_store_id(ctx);
        let text = post_commit_text.to_owned();
        ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<PopupListStore>(key).insert(
                editor_id,
                PopupListState {
                    editor: editor_id,
                    popup: popup_id,
                    frame,
                    text,
                    count: 0,
                    selected: 0,
                    armed: false,
                    accept: false,
                    dismissed: true,
                    rows: Vec::new(),
                    area_rect: egui::Rect::NOTHING,
                },
            );
        });
    }

    /// Clear any dismissed popup state for `editor_id` (for example after switching scopes or
    /// explicitly focusing the search input) so suggestions can reopen immediately.
    pub fn clear_dismissed(ctx: &egui::Context, editor_id: egui::Id) {
        let key = popup_store_id(ctx);
        ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<PopupListStore>(key).remove(&editor_id);
        });
    }

    /// Intercept `Escape`, `ArrowDown`, `ArrowUp`, and armed `Enter` / `Tab` BEFORE `egui::TextEdit`
    /// runs so single-line editors do not swallow arrow keys or surrender focus on `Enter` / `Tab`.
    pub fn prepare_input(ui: &Ui, editor_id: egui::Id) {
        let ctx = ui.ctx();
        if Self::dismiss_on_escape_for(ctx, editor_id) {
            return;
        }
        if !ctx.memory(|m| m.has_focus(editor_id)) {
            return;
        }
        let frame = ctx.cumulative_frame_nr();
        let key = popup_store_id(ctx);
        let stored = ctx.data(|d| d.get_temp::<PopupListStore>(key).and_then(|store| store.get(&editor_id).cloned()));
        let Some(mut popup) = stored else {
            return;
        };
        let is_live_open = popup_state_is_live(&popup, frame);
        if !is_live_open && !popup.dismissed {
            return;
        }
        let text_mutated_this_frame = ctx.input(|i| {
            i.raw.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Text(_)
                        | egui::Event::Paste(_)
                        | egui::Event::Key { key: egui::Key::Backspace | egui::Key::Delete, pressed: true, .. }
                )
            })
        });
        if text_mutated_this_frame {
            return;
        }
        let mut consumed = false;
        ctx.input_mut(|input| {
            let mut owned = Vec::new();
            for event in &input.raw.events {
                if let egui::Event::Key { key, pressed: true, modifiers, .. } = event
                    && *modifiers == egui::Modifiers::NONE
                {
                    if popup.dismissed {
                        match key {
                            egui::Key::ArrowDown | egui::Key::ArrowUp => {
                                popup.dismissed = false;
                                popup.armed = true;
                                popup.selected = 0;
                            }
                            _ => continue,
                        }
                    } else {
                        match key {
                            egui::Key::ArrowDown | egui::Key::ArrowUp if popup.count == 0 => {
                                // Reopened after a commit before `show` populates options:
                                // defer movement until the current count is known.
                                popup.selected = 0;
                            }
                            egui::Key::ArrowDown if !popup.armed => {
                                popup.armed = true;
                                popup.selected = 0;
                            }
                            egui::Key::ArrowUp if !popup.armed => {
                                popup.armed = true;
                                popup.selected = popup.count - 1;
                            }
                            egui::Key::ArrowDown => {
                                popup.selected = (popup.selected % popup.count + 1) % popup.count;
                            }
                            egui::Key::ArrowUp => {
                                popup.selected = (popup.selected % popup.count + popup.count - 1) % popup.count;
                            }
                            egui::Key::Enter | egui::Key::Tab if popup.armed && popup.count > 0 => {
                                popup.accept = true;
                            }
                            _ => continue,
                        }
                    }
                    owned.push(*key);
                    consumed = true;
                }
            }
            if !owned.is_empty() {
                let keep = |event: &egui::Event| {
                    !matches!(
                        event,
                        egui::Event::Key { key, modifiers, .. }
                            if owned.contains(key) && *modifiers == egui::Modifiers::NONE
                    )
                };
                input.events.retain(keep);
                input.raw.events.retain(keep);
            }
        });
        if consumed {
            ctx.memory_mut(|m| {
                m.move_focus(egui::FocusDirection::None);
                m.request_focus(editor_id);
            });
            ctx.data_mut(|d| {
                d.get_temp_mut_or_default::<PopupListStore>(key).insert(editor_id, popup);
            });
        }
    }

    /// Render the popup list anchored to `self.anchor` and owned by `response`.
    /// Returns the picked option index when chosen by pointer press/click or armed `Enter`/`Tab`.
    pub fn show(&self, ui: &Ui, response: &egui::Response) -> Option<usize> {
        let ctx = ui.ctx();
        let editor_id = self.editor_id.unwrap_or(response.id);
        if crate::text_menu_open(ctx, editor_id) {
            return None;
        }

        let frame = ctx.cumulative_frame_nr();
        let store_key = popup_store_id(ctx);
        let picked_by_press = editor_id.with("popup_list_picked_by_press");
        let scrolling_chrome = editor_id.with("popup_list_scrolling_chrome");

        let prev_visible = ctx
            .data(|d| d.get_temp::<PopupListStore>(store_key).and_then(|store| store.get(&editor_id).cloned()))
            .filter(|p| p.popup == self.popup_id && popup_state_is_live(p, frame));
        let press_pos = ctx.input(|i| i.pointer.primary_pressed().then(|| i.pointer.interact_pos()).flatten());
        let pressed_row = press_pos.and_then(|pos| prev_visible.as_ref()?.rows.iter().position(|r| r.contains(pos)));
        let pressed_in_popup_chrome = press_pos
            .is_some_and(|pos| {
                pressed_row.is_none() && prev_visible.as_ref().is_some_and(|p| p.area_rect.is_positive() && p.area_rect.contains(pos))
            });
        if pressed_in_popup_chrome {
            ctx.data_mut(|d| d.insert_temp(scrolling_chrome, true));
            response.request_focus();
        }
        let holding_popup_chrome = ctx.data(|d| d.get_temp::<bool>(scrolling_chrome)).unwrap_or(false);
        if holding_popup_chrome {
            if ctx.input(|i| i.pointer.any_down()) {
                response.request_focus();
            } else {
                ctx.data_mut(|d| d.remove::<bool>(scrolling_chrome));
                response.request_focus();
            }
        }

        let released_after_press =
            ctx.data(|d| d.get_temp::<bool>(picked_by_press)).is_some() && ctx.input(|i| i.pointer.any_released());
        if released_after_press {
            ctx.data_mut(|d| d.remove::<bool>(picked_by_press));
            response.request_focus();
        }

        let has_focus = ctx.memory(|m| m.has_focus(editor_id)) || pressed_row.is_some() || pressed_in_popup_chrome || holding_popup_chrome;
        if !has_focus {
            ctx.data_mut(|d| {
                d.get_temp_mut_or_default::<PopupListStore>(store_key).remove(&editor_id);
            });
            return None;
        }

        let previous = ctx
            .data(|d| d.get_temp::<PopupListStore>(store_key).and_then(|store| store.get(&editor_id).cloned()))
            .filter(|p| p.popup == self.popup_id);
        let reopened = response.changed() || response.clicked();
        let dismissed = previous.as_ref().is_some_and(|p| p.dismissed && p.text == self.current_text) && !reopened;

        let mut state = match previous {
            Some(mut p) if p.text == self.current_text => {
                p.dismissed = dismissed;
                p
            }
            _ => PopupListState {
                editor: editor_id,
                popup: self.popup_id,
                frame: 0,
                text: self.current_text.to_owned(),
                count: 0,
                selected: 0,
                armed: self.start_armed,
                accept: false,
                dismissed,
                rows: Vec::new(),
                area_rect: egui::Rect::NOTHING,
            },
        };

        if ctx.dragged_id().is_some_and(|id| id != editor_id) && !holding_popup_chrome {
            state.dismissed = true;
        }

        state.frame = frame;
        state.count = self.options.len();
        state.selected = state.selected.min(self.options.len().saturating_sub(1));

        if self.options.is_empty() || state.dismissed {
            state.accept = false;
            state.armed = false;
            state.rows.clear();
            state.area_rect = egui::Rect::NOTHING;
            ctx.data_mut(|d| {
                let store = d.get_temp_mut_or_default::<PopupListStore>(store_key);
                if store.len() > 64 {
                    store.retain(|_, v| v.frame.saturating_add(120) >= frame);
                }
                store.insert(editor_id, state);
            });
            return None;
        }

        let mut picked = if let Some(row_idx) = pressed_row {
            (row_idx < self.options.len()).then_some(row_idx)
        } else if state.accept && state.armed {
            (state.selected < self.options.len()).then_some(state.selected)
        } else {
            None
        };
        state.accept = false;

        let footer = if self.hint.is_empty() {
            solidcraft_ui_text::tr_label("↑ ↓ choose · Enter / Tab complete · Esc dismiss")
        } else {
            self.hint
        };
        if let Some(clicked_idx) =
            popup_list_with_icons(ctx, self.popup_id, self.anchor, state.armed.then_some(state.selected), self.options, footer, self.icons)
            && picked.is_none()
            && !released_after_press
        {
            picked = (clicked_idx < self.options.len()).then_some(clicked_idx);
        }

        state.rows = ctx.data(|d| d.get_temp::<Vec<egui::Rect>>(self.popup_id.with("rows"))).unwrap_or_default();
        state.area_rect = ctx.data(|d| d.get_temp::<egui::Rect>(self.popup_id.with("area_rect"))).unwrap_or(egui::Rect::NOTHING);
        ctx.data_mut(|d| {
            let store = d.get_temp_mut_or_default::<PopupListStore>(store_key);
            if store.len() > 64 {
                store.retain(|_, v| v.frame.saturating_add(120) >= frame);
            }
            store.insert(editor_id, state);
        });

        if let Some(chosen_idx) = picked {
            response.request_focus();
            if pressed_row.is_some() && !ctx.input(|i| i.pointer.primary_released()) {
                ctx.data_mut(|d| d.insert_temp(picked_by_press, true));
            }
            ctx.data_mut(|d| {
                d.get_temp_mut_or_default::<PopupListStore>(store_key).remove(&editor_id);
            });
            return Some(chosen_idx);
        }
        None
    }
}

/// Semantic kind of a [`Chip`]: plain action/navigation or removable filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChipKind {
    /// Action, toggle, or breadcrumb navigation chip. Never renders a close glyph.
    #[default]
    Action,
    /// Removable filter chip with a trailing vector close cross.
    Removable,
}

/// Tokenised pill chip supporting action and removable variants, optional middle ellipsis,
/// keyboard focus rings, contrast-safe selection ink, disabled dimming, and square themes.
/// Tokens: `control_height`, `control_fill/border`, `selected_bg`, `hover`, `form_ink/dim/primary`,
/// `radius_xl`, `font_small`, `space_4/6/8/10`.
pub struct Chip<'a> {
    pub label: &'a str,
    pub kind: ChipKind,
    pub selected: bool,
    pub middle_elide: bool,
    pub max_width: Option<f32>,
    pub tooltip: Option<&'a str>,
    pub target: Option<&'a str>,
}

impl<'a> Chip<'a> {
    /// Action or navigation chip (never renders a close glyph).
    pub fn action(label: &'a str) -> Self {
        Self { label, kind: ChipKind::Action, selected: false, middle_elide: false, max_width: None, tooltip: None, target: None }
    }

    /// Removable filter chip (renders a trailing vector cross with reserved width).
    pub fn removable(label: &'a str) -> Self {
        Self { label, kind: ChipKind::Removable, selected: false, middle_elide: false, max_width: None, tooltip: None, target: None }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn middle_elide(mut self, middle_elide: bool) -> Self {
        self.middle_elide = middle_elide;
        self
    }

    pub fn max_width(mut self, max_width: f32) -> Self {
        self.max_width = Some(max_width);
        self
    }

    pub fn tooltip(mut self, tooltip: &'a str) -> Self {
        self.tooltip = Some(tooltip);
        self
    }

    pub fn target(mut self, target: &'a str) -> Self {
        self.target = Some(target);
        self
    }

    pub fn show(self, ui: &mut Ui) -> egui::Response {
        let t = Tokens::get();
        let enabled = ui.is_enabled();
        let font = if self.selected { crate::type_face::semibold(t.font_small) } else { egui::FontId::proportional(t.font_small) };
        let height = (t.control_height - t.space_4).max(22.0);
        let radius: u8 = if t.radius_xl == 0 { 0 } else { t.radius_xl.min((height * 0.5).floor() as u8) };

        let pad_left = t.space_8;
        let pad_right = if self.kind == ChipKind::Removable { t.space_6 } else { t.space_8 };
        let cross_gap = if self.kind == ChipKind::Removable { t.space_6 } else { 0.0 };
        let cross_slot = if self.kind == ChipKind::Removable { t.space_10 } else { 0.0 };
        let trailing = cross_gap + cross_slot + pad_right;

        let container_w = dimension(ui.max_rect().width());
        let cap = self.max_width.map(dimension).map_or(container_w, |w| if container_w > 0.0 { w.min(container_w) } else { w });
        let raw_w = ui.painter().layout_no_wrap(self.label.to_owned(), font.clone(), t.form_ink).size().x.ceil();
        let natural_w = pad_left + raw_w + trailing;
        let width = if cap > 0.0 { natural_w.min(cap).max((pad_left + trailing).min(cap)) } else { natural_w };

        let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
        if enabled && response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let hot = enabled && response.hovered();
        let fill = if !enabled {
            t.control_fill.gamma_multiply(0.65)
        } else if self.selected {
            t.selected_bg
        } else if hot {
            t.hover
        } else {
            t.control_fill
        };
        let ink = if !enabled {
            t.form_dim.gamma_multiply(0.65)
        } else if self.selected {
            crate::layout::ink_on(&t, t.selected_bg, t.form_primary, 4.5)
        } else {
            t.form_ink
        };
        let border = if enabled && response.has_focus() {
            egui::Stroke::new(1.5, t.form_primary)
        } else if enabled && self.selected {
            egui::Stroke::new(1.0, t.form_primary)
        } else if hot {
            t.control_border_stroke(t.control_border.lerp_to_gamma(t.form_ink, 0.25))
        } else {
            t.control_border_stroke(t.control_border)
        };
        ui.painter().rect(rect, radius, fill, border, egui::StrokeKind::Inside);
        t.button_bevel_with_radius(ui, &response, self.selected, radius);

        let text_left = (rect.left() + pad_left).min(rect.right());
        let text_right = (rect.right() - trailing).max(text_left);
        let text_rect = egui::Rect::from_min_max(egui::pos2(text_left, rect.top()), egui::pos2(text_right, rect.bottom()));
        let elided = if self.middle_elide {
            let shown = crate::text::ellipsize_middle(ui, self.label, font.clone(), text_rect.width());
            let was_elided = shown != self.label;
            paint_text(ui, text_rect, &shown, font, ink, false);
            was_elided
        } else {
            super::text::paint_text_elided(ui, text_rect, self.label, font, ink, false)
        };

        if self.kind == ChipKind::Removable && rect.width() >= cross_slot + pad_right {
            let cross_center = egui::pos2(rect.right() - pad_right - cross_slot * 0.5, rect.center().y);
            let cross_side = t.space_8.min(cross_slot);
            let cross_rect = egui::Rect::from_center_size(cross_center, vec2(cross_side, cross_side));
            let cross_ink = if !enabled {
                t.form_dim.gamma_multiply(0.55)
            } else if hot {
                ink
            } else if self.selected {
                ink.gamma_multiply(0.85)
            } else {
                t.form_dim
            };
            crate::icons::glyphs::cross(ui.painter(), cross_rect, egui::Stroke::new(1.5, cross_ink));
        }

        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, self.label));
        if let Some(target) = self.target {
            solidcraft_ui_registry::publish_target(target, rect);
        }
        if let Some(tip) = self.tooltip {
            response.backing_on_hover_text(tip)
        } else if elided {
            response.backing_on_hover_text(self.label)
        } else {
            response
        }
    }
}

/// Compact navigation/breadcrumb action chip. Never draws a close glyph and middle-elides when bounded.
pub fn nav_chip(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    Chip::action(label).selected(selected).middle_elide(true).show(ui)
}

/// Compact removable filter chip with a trailing vector close cross.
pub fn removable_chip(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    Chip::removable(label).selected(selected).show(ui)
}

/// Compact draggable library thumbnail, retaining the caller's distinct payload type.
/// Tokens: space_16, radius_sm, border.
pub fn color_thumbnail<T: Send + Sync + 'static>(ui: &mut Ui, id: egui::Id, color: egui::Color32, tip: &str, payload: T) -> egui::Response {
    let t = Tokens::get();
    ui.dnd_drag_source(id, payload, |ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(t.space_16, t.space_16), egui::Sense::hover());
        ui.painter().rect(rect, t.radius_sm, color, t.control_border_stroke(t.border), egui::StrokeKind::Inside);
    })
    .response
    .backing_on_hover_text(tip)
}
