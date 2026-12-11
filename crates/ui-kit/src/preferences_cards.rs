//! The controls the redesigned Preferences pages share: picture cards, toggle tiles, preset cards,
//! the help icon and the carousel. Sizes follow `docs/design/preferences/measurements.md`;
//! every colour comes from `Tokens`. A card sizes to the width its container gives it and its
//! figure keeps the figure's aspect ratio.
use super::{metrics::dimension, preferences::centred_text};
use crate::BackingTooltipExt as _;
use egui::{Color32, FontId, Painter, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use solidcraft_panel_layout::form::{FigureMark, PictureOption};
use solidcraft_theme::Tokens;

/// How a card or tile looks in a state. Kept separate from painting so the state rules can be tested.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardLook {
    /// Border width in points: 2 when selected, else 1.
    pub border: f32,
    pub fill: CardFill,
    pub ink: CardInk,
    pub bold: bool,
    /// Multiplier on every colour; a disabled card is dimmed.
    pub alpha: f32,
    /// A keyboard focus ring outside the border.
    pub focus_ring: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardFill {
    Face,
    Hover,
    Selected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardInk {
    Text,
    Accent,
}

pub(super) fn card_look(selected: bool, enabled: bool, hovered: bool, focused: bool) -> CardLook {
    CardLook {
        border: if selected { 2.0 } else { 1.0 },
        fill: if selected {
            CardFill::Selected
        } else if enabled && hovered {
            CardFill::Hover
        } else {
            CardFill::Face
        },
        ink: if selected { CardInk::Accent } else { CardInk::Text },
        bold: selected,
        alpha: if enabled { 1.0 } else { 0.5 },
        focus_ring: enabled && focused,
    }
}

/// What a picture card or toggle tile shows.
pub struct Card<'a> {
    pub label: &'a str,
    /// One short line under the label ("default", "Built in").
    pub sub: Option<&'a str>,
    /// Selected (radio) or on (tile).
    pub selected: bool,
    pub enabled: bool,
    /// The small "has options" disc at the top right.
    pub options: Option<&'a str>,
    /// An accent check at the top right (picture cards only).
    pub check: bool,
    /// Width over height of the figure.
    pub aspect: f32,
    pub figure: &'a dyn Fn(&Painter, Rect),
}

/// The width of one of `columns` cards in `available` points with `gap` between them.
pub(super) fn card_width(available: f32, columns: usize, gap: f32) -> f32 {
    let columns = columns.max(1) as f32;
    let available = dimension(available);
    ((available - gap.max(0.0) * (columns - 1.0)) / columns).max(0.0)
}

fn card_height(t: &Tokens, width: f32, card: &Card) -> f32 {
    let pad = t.space_4;
    let aspect = if card.aspect.is_finite() && card.aspect > 0.01 { card.aspect } else { 1.0 };
    let figure = ((width - 2.0 * pad).max(0.0) / aspect).min(dimension(f32::MAX));
    let sub = if card.sub.is_some() { t.space_14 } else { 0.0 };
    pad + figure + gap(t) + t.space_16 + sub + pad + 1.0
}

fn gap(t: &Tokens) -> f32 {
    (t.space_4 + t.space_6) * 0.5
}

/// A bounded settings row/card using the same selection treatment as picture cards.
pub fn settings_row_card<R>(ui: &mut Ui, selected: bool, height: f32, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    let t = Tokens::get();
    let (rect, response) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), height), Sense::hover());
    let look = card_look(selected, ui.is_enabled(), false, false);
    ui.painter().rect(
        rect,
        t.radius_lg,
        if selected { t.selected_bg } else { t.control_fill },
        Stroke::new(look.border, if selected { t.form_primary } else { t.dialog_border }),
        StrokeKind::Inside,
    );
    let inner = rect.shrink2(vec2(t.space_10, 0.0));
    let result = ui
        .scope_builder(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(inner));
            ui.set_min_size(inner.size());
            add(ui)
        })
        .inner;
    egui::InnerResponse { inner: result, response }
}

fn paint_card(ui: &mut Ui, card: &Card, width: f32, tile: bool) -> Response {
    super::settings_search::note_unlabelled(ui, &[card.label]);
    if super::settings_search::querying(ui) && !super::settings_search::visible(ui, &[card.label, card.sub.unwrap_or("")]) {
        return super::settings_search::hidden_response(ui);
    }
    let t = Tokens::get();
    let width = dimension(width);
    let enabled = card.enabled && ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(vec2(width, card_height(&t, width, card)), if enabled { Sense::click() } else { Sense::hover() });
    // Labelled compound rows own their search index (settings_picture_choices, for example).
    // Standalone cards and tiles are independently searchable settings.
    if super::layout::label(ui).is_empty() {
        super::settings_search::remember(ui, card.label, rect);
        super::settings_search::follow(ui, card.label, rect);
    }
    let look = card_look(card.selected, enabled, response.hovered(), response.has_focus());
    let p = ui.painter();
    let dim = |c: Color32| c.gamma_multiply(look.alpha);
    let fill = match look.fill {
        CardFill::Selected => t.selected_bg,
        CardFill::Hover => t.hover,
        CardFill::Face => t.control_fill,
    };
    let border = if card.selected { t.form_primary } else { t.dialog_border };
    let radius = f32::from(t.radius_lg);
    p.rect(rect, radius, dim(fill), Stroke::new(look.border, dim(border)), StrokeKind::Inside);
    if look.focus_ring {
        p.rect_stroke(rect.expand(t.space_2), radius + t.space_2, Stroke::new(t.space_2, t.form_primary), StrokeKind::Outside);
    }
    let inset = t.space_4;
    let figure = Rect::from_min_size(
        rect.min + vec2(inset, inset),
        vec2((rect.width() - 2.0 * inset).max(0.0), ((rect.width() - 2.0 * inset).max(0.0) / card.aspect.max(0.01)).min(rect.height())),
    );
    if figure.is_positive() {
        let figure_painter = p.with_clip_rect(figure.intersect(p.clip_rect()));
        (card.figure)(&figure_painter, figure);
        if !enabled {
            p.rect_filled(figure, (radius - inset).max(0.0), t.control_fill.gamma_multiply(0.5));
        }
    }
    let ink = match look.ink {
        CardInk::Accent => t.selected_ink,
        CardInk::Text => t.form_ink,
    };
    let font = if look.bold { crate::type_face::semibold(t.font_label) } else { FontId::proportional(t.font_label) };
    let label_rect =
        Rect::from_min_size(pos2(rect.left() + t.space_2, figure.bottom() + gap(&t)), vec2((rect.width() - 2.0 * t.space_2).max(0.0), t.space_16));
    centred_text(p, label_rect, card.label, font, dim(ink));
    if let Some(sub) = card.sub {
        let sub_rect = Rect::from_min_size(pos2(label_rect.left(), label_rect.bottom()), vec2(label_rect.width(), t.space_14));
        centred_text(p, sub_rect, sub, FontId::proportional(t.font_small), dim(t.form_dim));
    }
    let corner = pos2(rect.right() - t.space_6, rect.top() + t.space_6);
    if tile {
        // The checkbox in the corner: 15 points, radius 4, accent with a tick when on.
        let size = t.space_14 + 1.0;
        let box_rect = Rect::from_min_size(corner - vec2(size, 0.0), vec2(size, size));
        if card.selected {
            p.rect_filled(box_rect, t.space_4, dim(t.form_primary));
            tick(p, box_rect, dim(t.on_accent));
        } else {
            p.rect(box_rect, t.space_4, dim(t.control_fill), Stroke::new(1.0, dim(t.control_border)), StrokeKind::Inside);
        }
    } else if card.options.is_some() || card.check {
        let size = t.space_16;
        let centre = pos2(rect.right() - t.space_6 + 1.0 - size * 0.5, rect.top() + t.space_6 - 1.0 + size * 0.5);
        p.circle_filled(centre, size * 0.5, dim(t.form_primary));
        if card.check {
            tick(p, Rect::from_center_size(centre, vec2(size, size) * 0.75), dim(t.on_accent));
        } else {
            let dot = Rect::from_center_size(centre, vec2(size, size) * 0.6);
            crate::icons::paint_ink(p, dot, "settings", dim(t.on_accent));
        }
    }
    let kind = if tile { egui::Role::CheckBox } else { egui::Role::RadioButton };
    response.widget_info(|| egui::WidgetInfo::selected(kind, enabled, card.selected, card.label));
    solidcraft_ui_registry::publish_target(&format!("prefs:card:{}", card.label), rect);
    let response = response.backing_on_hover_text(card.label);
    let response = if let Some(options) = card.options { response.backing_on_hover_text(options) } else { response };
    if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response }
}

fn tick(p: &Painter, r: Rect, ink: Color32) {
    let w = (r.width() * 0.16).max(1.0);
    let a = pos2(r.left() + r.width() * 0.24, r.top() + r.height() * 0.52);
    let b = pos2(r.left() + r.width() * 0.42, r.top() + r.height() * 0.70);
    let c = pos2(r.left() + r.width() * 0.78, r.top() + r.height() * 0.32);
    p.line_segment([a, b], Stroke::new(w, ink));
    p.line_segment([b, c], Stroke::new(w, ink));
}

/// A radio card: a figure, a label and an optional sub-label. Click it to choose it.
pub fn picture_card(ui: &mut Ui, card: &Card, width: f32) -> Response {
    super::settings_search::note_unlabelled(ui, &[card.sub.unwrap_or("")]);
    paint_card(ui, card, width, false)
}

/// A real radio choice backed by the canonical preference figure painter.
pub struct PictureChoice<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub figure: fn(&Painter, Rect),
}

impl PictureChoice<'_> {
    fn card(&self, selected: bool, enabled: bool, aspect: f32) -> Card<'_> {
        Card { label: self.label, sub: None, selected, enabled, options: None, check: selected, aspect, figure: &self.figure }
    }
}

/// Indexed, wrapping picture choices. The row and every option point at the shipped cards.
pub fn settings_picture_choices(ui: &mut Ui, key: &str, label: &str, options: &[PictureChoice<'_>], selected: usize, enabled: bool) -> Option<usize> {
    let t = Tokens::get();
    settings_picture_choices_sized(
        ui,
        key,
        label,
        options,
        selected,
        enabled,
        PictureChoiceSize { width: t.space_24 * 4.0 + t.space_16 + t.space_4, aspect: 226.0 / 148.0, caption: true },
    )
}

/// Page-specific card proportions; the ordinary History/Browser composition keeps its defaults.
pub struct PictureChoiceSize {
    pub width: f32,
    pub aspect: f32,
    /// Omit a repeated caption when the enclosing section already names the setting.
    pub caption: bool,
}

pub fn settings_picture_choices_sized(
    ui: &mut Ui,
    key: &str,
    label: &str,
    options: &[PictureChoice<'_>],
    selected: usize,
    enabled: bool,
    size: PictureChoiceSize,
) -> Option<usize> {
    let t = Tokens::get();
    let available = dimension(ui.available_width());
    let width = options.iter().map(|o| super::ContentWidth::name(ui, o.label) + t.space_12).fold(size.width, f32::max).min(available);
    let ppp = ui.ctx().pixels_per_point().max(0.5);
    let width = (width * ppp).floor() / ppp;
    let columns = (((available + t.space_10) / (width + t.space_10).max(1.0)).floor() as usize).max(1);
    let rows = options.len().div_ceil(columns);
    let height = options.first().map_or(0.0, |o| card_height(&t, width, &o.card(selected == 0, enabled, size.aspect))) * rows as f32
        + rows.saturating_sub(1) as f32 * t.space_10
        + if size.caption { t.space_16 + t.space_10 } else { 0.0 };
    super::settings_form(ui, 0.0, |ui| {
        super::layout::sized_row(ui, label, height, |ui| {
            super::settings_search::note_choices(ui, &options.iter().map(|o| o.label).collect::<Vec<_>>());
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = vec2(t.space_10, t.space_10);
                // Use the real control child, including the scrollbar and form bounds. Round
                // down so the final card border fits together with every intervening gap.
                let available = dimension(ui.available_width());
                let width = (width.min(available) * ppp).floor() / ppp;
                let columns = (((available + t.space_10) / (width + t.space_10).max(1.0)).floor() as usize).max(1);
                if size.caption {
                    super::settings_inline_note(ui, label);
                }
                let mut picked = None;
                let mut indexed = super::settings_search::texts_hit(ui, &[label]);
                for (row, choices) in options.chunks(columns).enumerate() {
                    ui.horizontal_top(|ui| {
                        for (column, option) in choices.iter().enumerate() {
                            let index = row * columns + column;
                            let response = picture_card(ui, &option.card(selected == index, enabled, size.aspect), width);
                            solidcraft_ui_registry::publish_target(&format!("prefs:{key}:{}", option.key), response.rect);
                            solidcraft_ui_registry::publish_target(&format!("dialog:{label}:{}", option.label), response.rect);
                            if !indexed && super::settings_search::texts_hit(ui, &[option.label]) {
                                super::settings_search::remember(ui, option.label, response.rect);
                                indexed = true;
                            }
                            super::settings_search::follow(ui, option.label, response.rect);
                            if response.clicked() && enabled {
                                picked = Some(index);
                            }
                        }
                    });
                }
                picked
            })
            .inner
        })
    })
}

/// Paints a figure of [`FigureMark`]s into `rect`: its square from -1 to 1 (y up) centred and
/// fitted to the rect, in the figure colours of the theme, its strokes weighted for the size.
pub fn paint_figure_marks(p: &Painter, rect: Rect, marks: &[FigureMark]) {
    let t = Tokens::get();
    if !rect.is_positive() || !rect.is_finite() {
        return;
    }
    let side = rect.width().min(rect.height());
    // The marks span about -0.85 to 0.85: they fill the rect.
    let half = side * 0.58;
    let place = |q: &[f32; 2]| rect.center() + vec2(q[0], -q[1]) * half;
    // About 1.5 points on an icon a text row tall, heavier on a larger one.
    let weight = (side * 0.055).clamp(1.5, 2.5);
    let line = Stroke::new(weight, t.figure_line);
    for mark in marks {
        match mark {
            FigureMark::Line(points) => {
                p.add(egui::Shape::line(points.iter().map(place).collect(), line));
            }
            FigureMark::Guide(points) => {
                let points: Vec<_> = points.iter().map(place).collect();
                let dash = (side * 0.08).max(2.0);
                p.extend(egui::Shape::dashed_line(&points, Stroke::new(weight * 0.8, t.figure_reference), dash, dash * 0.7));
            }
            FigureMark::Fill(points) => {
                p.add(egui::Shape::convex_polygon(points.iter().map(place).collect(), t.figure_accent, Stroke::new(1.0, t.figure_accent)));
            }
            FigureMark::Circle { centre, radius } => {
                p.circle_stroke(place(centre), radius * half, line);
            }
        }
    }
}

/// Picture choices in a form row: a small icon tile per option side by side, a text row tall or a
/// little more, its figure ([`FigureMark`]s) and no caption. The option's label and help are its
/// tooltip and its accessible name. The selected tile has the selection fill and an accent border.
/// `selected` past the options selects none. True when a tile is clicked.
pub fn form_picture_choices(ui: &mut Ui, label: &str, options: &[PictureOption], selected: &mut usize) -> bool {
    let t = Tokens::get();
    let height = t.control_height + t.space_8;
    let size = vec2((height * 1.3).round(), height);
    let mut clicked = false;
    super::layout::sized_row(ui, label, height, |ui| {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing = vec2(t.space_6, t.space_6);
            for (index, option) in options.iter().enumerate() {
                let enabled = ui.is_enabled();
                let on = *selected == index;
                let (rect, response) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
                let look = card_look(on, enabled, response.hovered(), response.has_focus());
                let dim = |c: Color32| c.gamma_multiply(look.alpha);
                let fill = match look.fill {
                    CardFill::Selected => t.selected_bg,
                    CardFill::Hover => t.hover,
                    CardFill::Face => t.control_fill,
                };
                let border = Stroke::new(look.border, dim(if on { t.form_primary } else { t.dialog_border }));
                let radius = f32::from(t.radius_sm) + 2.0;
                let p = ui.painter();
                p.rect(rect, radius, dim(fill), border, StrokeKind::Inside);
                if look.focus_ring {
                    // Inside the tile: the row clips anything past it.
                    p.rect_stroke(
                        rect.shrink(look.border + 1.0),
                        (radius - look.border - 1.0).max(0.0),
                        Stroke::new(t.space_2, t.form_primary),
                        StrokeKind::Inside,
                    );
                }
                let figure = rect.shrink(t.space_2);
                paint_figure_marks(&p.with_clip_rect(figure.intersect(p.clip_rect())), figure, &option.figure);
                if !enabled {
                    p.rect_filled(rect, radius, t.control_fill.gamma_multiply(0.5));
                }
                let name = format!("{}: {}", solidcraft_ui_text::tr_label(label), option.label);
                response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, on, &name));
                let tip = if option.help.is_empty() { option.label.clone() } else { format!("{}\n{}", option.label, option.help) };
                let response = response.backing_on_hover_text(tip.as_str()).backing_on_disabled_hover_text(tip.as_str());
                let response = if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response };
                solidcraft_ui_registry::publish_target(&format!("dialog:{label}:{}", option.label), response.rect);
                solidcraft_ui_registry::publish_target(&format!("dialog:choice:{}", option.key), response.rect);
                if response.clicked() && enabled {
                    *selected = index;
                    clicked = true;
                }
            }
        });
    });
    clicked
}

/// A toggle tile: the same picture with a checkbox in the corner. Click it to flip `card.selected`.
pub fn toggle_tile(ui: &mut Ui, card: &Card, width: f32) -> Response {
    super::settings_search::note_unlabelled(ui, &[card.sub.unwrap_or("")]);
    paint_card(ui, card, width, true)
}

/// A preset card: an icon, a name, one word and a check. `icon` paints into the 38-point box in
/// the colour it is given.
pub fn preset_card(
    ui: &mut Ui,
    name: &str,
    word: &str,
    selected: bool,
    enabled: bool,
    icon: &dyn Fn(&Painter, Rect, Color32),
    width: f32,
) -> Response {
    super::settings_search::note_unlabelled(ui, &[name, word]);
    if super::settings_search::querying(ui) && !super::settings_search::visible(ui, &[name, word]) {
        return super::settings_search::hidden_response(ui);
    }
    let t = Tokens::get();
    let enabled = enabled && ui.is_enabled();
    let width = dimension(width);
    let height = t.space_24 * 3.0 - t.space_2;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), if enabled { Sense::click() } else { Sense::hover() });
    if super::layout::label(ui).is_empty() {
        super::settings_search::remember(ui, name, rect);
        super::settings_search::follow(ui, name, rect);
    }
    let look = card_look(selected, enabled, response.hovered(), response.has_focus());
    let dim = |c: Color32| c.gamma_multiply(look.alpha);
    let p = ui.painter();
    let fill = match look.fill {
        CardFill::Selected => t.selected_bg,
        CardFill::Hover => t.hover,
        CardFill::Face => t.control_fill,
    };
    let radius = f32::from(t.radius_lg) + t.space_2;
    p.rect(rect, radius, dim(fill), Stroke::new(look.border, dim(if selected { t.form_primary } else { t.dialog_border })), StrokeKind::Inside);
    if look.focus_ring {
        p.rect_stroke(rect.expand(t.space_2), radius + t.space_2, Stroke::new(t.space_2, t.form_primary), StrokeKind::Outside);
    }
    let box_size = t.space_24 + t.space_14;
    let box_rect = Rect::from_min_size(pos2(rect.left() + t.space_14, rect.center().y - box_size * 0.5), vec2(box_size, box_size));
    let box_fill = if selected { t.form_primary } else { t.pref_well };
    let box_ink = if selected { t.on_accent } else { t.form_dim };
    p.rect_filled(box_rect, f32::from(t.radius_lg) + t.space_2, dim(box_fill));
    icon(p, Rect::from_center_size(box_rect.center(), box_rect.size() * 0.55), dim(box_ink));
    let text_left = box_rect.right() + t.space_12;
    let text_width = (rect.right() - t.space_14 - t.space_24 - text_left).max(0.0);
    let name_font = crate::type_face::semibold(t.font_heading.min(t.font_subtitle));
    let name_ink = if selected { t.selected_ink } else { t.form_ink };
    let name_rect = Rect::from_min_size(pos2(text_left, rect.center().y - t.space_16), vec2(text_width, t.space_16));
    super::text::paint_text(ui, name_rect, name, name_font, dim(name_ink), false);
    let word_rect = Rect::from_min_size(pos2(text_left, name_rect.bottom()), vec2(text_width, t.space_16));
    super::text::paint_text(ui, word_rect, word, FontId::proportional(t.font_small), dim(t.form_dim), false);
    let p = ui.painter();
    if selected {
        let centre = pos2(rect.right() - t.space_14 - t.space_8 + 1.0, rect.center().y);
        p.circle_filled(centre, t.space_8 + 1.0, dim(t.form_primary));
        tick(p, Rect::from_center_size(centre, vec2(t.space_12, t.space_12)), dim(t.on_accent));
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, selected, name));
    solidcraft_ui_registry::publish_target(&format!("prefs:preset:{name}"), rect);
    if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response }
}

/// The (i) icon after a label: shows `text` as a tooltip on hover, and in a popover after a click,
/// Enter or Space, so a click, a touch or the keyboard reaches it too. Assistive technology reads
/// the same text. A click on the icon or outside the popover, or Escape, closes the popover.
pub fn help_icon(ui: &mut Ui, text: &str) -> Response {
    // The search hid the setting just before this icon, so the icon goes too (#16115).
    if super::settings_search::follows_hidden(ui) {
        return super::settings_search::hidden_response(ui);
    }
    let t = Tokens::get();
    let size = t.space_12 + 1.0;
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let popover = super::Container::new(ui.ctx(), super::Surface::Popup)
        .menu(&response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .width(ui.spacing().tooltip_width);
    let open = popover.is_open();
    let ink = if open || response.hovered() || response.has_focus() { t.form_ink } else { t.form_dim };
    let p = ui.painter();
    p.circle_stroke(rect.center(), size * 0.5 - 0.5, Stroke::new(1.0, ink));
    p.circle_filled(pos2(rect.center().x, rect.top() + size * 0.3), 0.9, ink);
    p.line_segment([pos2(rect.center().x, rect.top() + size * 0.46), pos2(rect.center().x, rect.bottom() - size * 0.24)], Stroke::new(1.2, ink));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), text));
    solidcraft_ui_registry::publish_target("prefs:help_icon", rect);
    popover.show(|ui| {
        let label = ui.label(text);
        solidcraft_ui_registry::publish_rect("prefs:help_icon:popover", label.rect);
    });
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    // The popover already shows the text; a tooltip on top of it would say it twice.
    if open { response } else { response.backing_on_hover_text(text) }
}

/// The host's text on a plugin card: its folder action, the enable check's name and, when a
/// newer version is offered, the Update button beside the check.
pub struct PluginCardLabels<'a> {
    pub show_in_folder: &'a str,
    pub enabled: &'a str,
    pub update: Option<&'a str>,
}

/// Inert plugin metadata displayed by the host's card.
pub struct PluginCardContent<'a> {
    pub key: &'a str,
    pub name: &'a str,
    pub version: &'a str,
    pub description: &'a str,
}

/// Installed add-on row: 12 pt padding, 36 pt mark and centred, unframed folder action.
pub fn settings_plugin_card(
    ui: &mut Ui,
    key: &str,
    name: &str,
    version: &str,
    description: &str,
    enabled: &mut bool,
    labels: &PluginCardLabels<'_>,
) -> egui::InnerResponse<(Response, Response)> {
    let card = settings_plugin_card_with_actions(ui, PluginCardContent { key, name, version, description }, enabled, labels, |_| ());
    let (folder, check, _) = card.inner.0;
    egui::InnerResponse { inner: (folder, check), response: card.response }
}

/// Installed plugin card with host-owned actions inside its existing frame.
/// The returned pair contains the folder/check/update responses and the host action result.
pub fn settings_plugin_card_with_actions<R>(
    ui: &mut Ui,
    content: PluginCardContent<'_>,
    enabled: &mut bool,
    labels: &PluginCardLabels<'_>,
    host_actions: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<((Response, Response, Option<Response>), R)> {
    let PluginCardContent { key, name, version, description } = content;
    let t = Tokens::get();
    let container = super::Container::new(ui.ctx(), super::Surface::Navigation);
    let frame = container
        .frame(ui.ctx(), t.control_fill, crate::frame::Side::Left)
        .stroke(Stroke::new(1.0, t.dialog_border))
        .corner_radius(t.radius_lg)
        .inner_margin(t.space_12);
    container.show_frame(ui, frame, ui.max_rect(), |ui| {
        ui.set_min_width(dimension(ui.available_width()));
        if !*enabled {
            ui.multiply_opacity(0.55);
        }
        let width = dimension(ui.available_width());
        let tile_side = t.space_24 + t.space_12;
        let folder_label = labels.show_in_folder;
        let folder_font = FontId::proportional(t.font_body);
        let folder_galley = ui.painter().layout_no_wrap(folder_label.into(), folder_font, t.form_dim);
        let folder_width = folder_galley.size().x + t.space_8 * 2.0 + t.space_14 + t.space_6;
        let update_galley = labels.update.map(|label| ui.painter().layout_no_wrap(label.into(), FontId::proportional(t.font_body), t.form_ink));
        let update_width = update_galley.as_ref().map_or(0.0, |galley| galley.size().x + t.space_12 * 2.0 + t.space_8);
        let actions_width = folder_width + t.space_12 + super::switch_size().x + update_width;
        let beside = width >= tile_side + t.space_12 * 2.0 + actions_width + t.form_label_width;
        let text_width = (width - tile_side - t.space_12 - if beside { actions_width + t.space_12 } else { 0.0 }).max(1.0);
        let version_galley = ui.painter().layout_no_wrap(version.into(), FontId::proportional(t.font_small), t.form_dim);
        let title = ui.painter().layout(
            name.into(),
            crate::type_face::semibold(t.font_button),
            t.form_ink,
            (text_width - version_galley.size().x - t.space_8).max(1.0),
        );
        let header_height = title.size().y.max(t.space_16 + t.space_2);
        let body = ui.painter().layout(description.into(), FontId::proportional(t.font_body), t.form_dim, text_width);
        let text_height = header_height + if description.is_empty() { 0.0 } else { t.space_2 + body.size().y };
        let content_height = tile_side.max(text_height);
        let height = content_height + if beside { 0.0 } else { t.space_8 + t.space_24 };
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let header_center = rect.top() + content_height / 2.0;
        let tile = Rect::from_center_size(pos2(rect.left() + tile_side / 2.0, header_center), vec2(tile_side, tile_side));
        ui.painter().rect_filled(tile, t.radius_lg, t.selected_bg);
        crate::icons::paint_ink(ui.painter(), tile.shrink(t.space_8), "settings_plug", t.form_primary);
        solidcraft_ui_registry::publish_rect(&format!("prefs:plugin:{key}:icon"), tile);
        let at = pos2(tile.right() + t.space_12, header_center - text_height / 2.0);
        let title_rect = Rect::from_min_size(at, title.size());
        solidcraft_ui_registry::publish_rect(&format!("prefs:plugin:{key}:title"), title_rect);
        let version_at = pos2(at.x + title.size().x + t.space_8, at.y + (header_height - version_galley.size().y) / 2.0);
        ui.painter().galley(pos2(at.x, at.y + (header_height - title.size().y) / 2.0), title, t.form_ink);
        ui.painter().galley(version_at, version_galley, t.form_dim);
        if !description.is_empty() {
            ui.painter().galley(at + vec2(0.0, header_height + t.space_2), body, t.form_dim);
        }
        let center_y = if beside { rect.center().y } else { rect.bottom() - t.space_12 };
        let switch = super::switch_size();
        let check_rect = Rect::from_center_size(pos2(rect.right() - switch.x / 2.0, center_y), switch);
        let update_rect = Rect::from_min_size(
            pos2(check_rect.left() - t.space_12 - (update_width - t.space_8), center_y - t.control_height / 2.0),
            vec2((update_width - t.space_8).max(0.0), t.control_height),
        );
        let folder_rect = Rect::from_min_size(
            pos2(check_rect.left() - t.space_12 - update_width - folder_width, center_y - t.space_12),
            vec2(folder_width, t.space_24),
        );
        let folder = ui.interact(folder_rect, ui.make_persistent_id("plugin_folder"), Sense::click());
        // Quiet actions retain their focus affordance without a button surface.
        if folder.has_focus() {
            ui.painter().rect_stroke(folder_rect, t.control_radius, Stroke::new(1.0, t.form_primary), StrokeKind::Inside);
        }
        let icon = Rect::from_center_size(pos2(folder_rect.left() + t.space_8 + t.space_14 / 2.0, center_y), vec2(t.space_14, t.space_14));
        crate::icons::paint_ink(ui.painter(), icon, "folder", t.form_dim);
        ui.painter().galley(pos2(icon.right() + t.space_6, center_y - folder_galley.size().y / 2.0), folder_galley, t.form_dim);
        folder.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), folder_label));
        if folder.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        // The switch reads on or off at full strength on a dimmed (turned-off) card.
        let check = ui
            .scope(|ui| {
                ui.set_opacity(1.0);
                super::switch_at(ui, check_rect, &format!("{name}: {}", labels.enabled), enabled)
            })
            .inner;
        // A turned-off card is dimmed; its Update button is not.
        let update = labels.update.map(|label| {
            ui.scope(|ui| {
                ui.set_opacity(1.0);
                super::button_at(ui, "plugin_update", update_rect, label, super::Button::Primary)
            })
            .inner
        });
        ((folder, check, update), host_actions(ui))
    })
}
