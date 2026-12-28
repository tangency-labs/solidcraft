//! Unified, domain-agnostic search & filter bar and removable filter-chip strip.
//!
//! Provides [`FilterSearchBar`] (plain search or scoped `[ Scope ▾ | Search… × ]` with optional
//! leading search icon, properly padded inline text input, crisp vector clear button, and
//! focus-safe [`crate::PopupList`] autocomplete) and [`FilterChipStrip`] (wrapping removable
//! chips, optional match-mode toggle, and optional clear-all action with 0 pt height when empty).
//!
//! All colours, typography, radii and spacing come from `solidcraft_theme::Tokens`.

use crate::BackingTooltipExt as _;
use crate::metrics::dimension;
use egui::{Rect, Response, Ui, pos2, vec2};
use solidcraft_theme::Tokens;

/// Token-derived spacing and sizing metrics for [`FilterSearchBar`].
///
/// Exposed so callers and tests can inspect exact inset, gap, divider and clear-button dimensions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SearchBarMetrics {
    /// Outer bar height (`>= 28.0 pt`).
    pub height: f32,
    /// Leading inset before the category dropdown label (`8–10 pt`: `t.space_10`).
    pub category_left_inset: f32,
    /// Horizontal gap between the category label and dropdown chevron (`6–8 pt`: `t.space_6`).
    pub category_chevron_gap: f32,
    /// Square size of the dropdown chevron indicator (`t.space_10`).
    pub chevron_size: f32,
    /// Horizontal gap between the chevron right edge and the vertical divider (`8–10 pt`: `t.space_8`).
    pub chevron_divider_gap: f32,
    /// Stroke width reserved for the subtle vertical hairline divider (`1.0 pt`).
    pub divider_width: f32,
    /// Top/bottom inset for the vertically centered divider hairline (`t.space_6`).
    pub divider_inset_y: f32,
    /// Leading inset between the divider right edge and the editable text (`10–12 pt`: `t.space_10`).
    pub divider_text_gap: f32,
    /// Leading inset before the optional search icon (`t.space_10`).
    pub search_icon_left_inset: f32,
    /// Square size of the optional leading search icon (`t.space_14`).
    pub search_icon_size: f32,
    /// Gap between the leading search icon and editable text (`t.space_8`).
    pub search_icon_text_gap: f32,
    /// Trailing inset between editable text and the clear button or right border (`8–10 pt`: `t.space_8`).
    pub trailing_text_inset: f32,
    /// Interactive hit-target width of the clear button (`28–30 pt`).
    pub clear_target_width: f32,
    /// Right inset between the clear button hover pill and the outer border (`t.space_4`).
    pub clear_pill_right_inset: f32,
    /// Visible vector cross size inside the clear button (`14–15 pt`: `t.space_14`).
    pub clear_icon_size: f32,
    /// Stroke weight for the clear button's vector cross (`1.75 pt`).
    pub clear_icon_stroke: f32,
}

impl SearchBarMetrics {
    /// Compute canonical search-bar metrics from `t`.
    pub fn from_tokens(t: &Tokens) -> Self {
        Self {
            height: t.control_height.max(28.0),
            category_left_inset: t.space_10,
            category_chevron_gap: t.space_6,
            chevron_size: t.space_10,
            chevron_divider_gap: t.space_8,
            divider_width: 1.0,
            divider_inset_y: t.space_6,
            divider_text_gap: t.space_10,
            search_icon_left_inset: t.space_10,
            search_icon_size: t.space_14,
            search_icon_text_gap: t.space_8,
            trailing_text_inset: t.space_8,
            clear_target_width: (t.control_height + t.space_2).clamp(28.0, 30.0),
            clear_pill_right_inset: t.space_4,
            clear_icon_size: t.space_14.clamp(14.0, 15.0),
            clear_icon_stroke: 1.75,
        }
    }
}

/// Resolved geometry of a [`FilterSearchBar`] frame, shared between painting and tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SearchBarLayout {
    pub outer: Rect,
    pub mode_rect: Option<Rect>,
    pub mode_text_rect: Option<Rect>,
    pub chevron_rect: Option<Rect>,
    pub divider_x: Option<f32>,
    pub search_icon_rect: Option<Rect>,
    pub editor_rect: Rect,
    pub text_rect: Rect,
    pub clear_rect: Option<Rect>,
    pub clear_pill_rect: Option<Rect>,
    pub clear_icon_rect: Option<Rect>,
}

impl SearchBarLayout {
    /// Deterministically compute all sub-rectangles within `outer` without any overlap.
    pub fn compute(
        outer: Rect,
        m: &SearchBarMetrics,
        mode_label_width: Option<f32>,
        show_search_icon: bool,
        show_clear: bool,
    ) -> Self {
        let width = dimension(outer.width());
        let height = dimension(outer.height());
        let outer = Rect::from_min_size(outer.min, vec2(width, height));

        // 1. Optional trailing clear button.
        let (clear_rect, clear_pill_rect, clear_icon_rect, content_right) = if show_clear && width > 0.0 {
            let clear_w = m.clear_target_width.min((width * 0.35).max(0.0));
            let c_rect = Rect::from_min_max(pos2(outer.right() - clear_w, outer.top()), outer.max);
            let pill_w = (clear_w - m.clear_pill_right_inset * 2.0).max(m.clear_icon_size.min(clear_w)).min(clear_w);
            let pill_h = (height - 6.0).max(m.clear_icon_size.min(height)).min(height);
            let p_rect = Rect::from_center_size(c_rect.center(), vec2(pill_w, pill_h));
            let icon_side = m.clear_icon_size.min(c_rect.width()).min(height);
            let i_rect = Rect::from_center_size(c_rect.center(), vec2(icon_side, icon_side));
            (Some(c_rect), Some(p_rect), Some(i_rect), c_rect.left())
        } else {
            (None, None, None, outer.right())
        };

        // 2. Optional leading category/scope segment + vertical hairline divider.
        let (mode_rect, mode_text_rect, chevron_rect, divider_x, after_mode_x) = if let Some(label_w) = mode_label_width {
            let label_w = dimension(label_w).ceil();
            let natural_mode_w = m.category_left_inset + label_w + m.category_chevron_gap + m.chevron_size + m.chevron_divider_gap;
            let usable = (content_right - outer.left()).max(0.0);
            let max_mode_w = ((usable - m.divider_width - 56.0).max(48.0)).min(width * 0.45).min(usable);
            let min_mode_w = (m.category_left_inset + m.category_chevron_gap + m.chevron_size + m.chevron_divider_gap + 12.0).min(max_mode_w);
            let mode_w = natural_mode_w.clamp(min_mode_w, max_mode_w);
            let m_rect = Rect::from_min_size(outer.min, vec2(mode_w, height));
            let div_x = m_rect.right();
            let chev_right = (m_rect.right() - m.chevron_divider_gap).max(m_rect.left());
            let chev_left = (chev_right - m.chevron_size).max(m_rect.left());
            let chev_side = (chev_right - chev_left).min(height);
            let c_rect = Rect::from_min_max(
                pos2(chev_left, outer.center().y - chev_side * 0.5),
                pos2(chev_right, outer.center().y + chev_side * 0.5),
            );
            let text_left = (m_rect.left() + m.category_left_inset).min(chev_left);
            let text_right = (chev_left - m.category_chevron_gap).max(text_left);
            let t_rect = Rect::from_min_max(pos2(text_left, outer.top()), pos2(text_right, outer.bottom()));
            let next_x = (div_x + m.divider_width).min(content_right);
            (Some(m_rect), Some(t_rect), Some(c_rect), Some(div_x), next_x)
        } else {
            (None, None, None, None, outer.left())
        };

        // 3. Optional leading search icon & editable segment.
        let (search_icon_rect, editor_rect, text_left_pad) = if show_search_icon && content_right > after_mode_x {
            let lead_inset = if divider_x.is_some() { m.divider_text_gap } else { m.search_icon_left_inset };
            let icon_left = (after_mode_x + lead_inset).min(content_right);
            let icon_right = (icon_left + m.search_icon_size).min(content_right);
            let icon_side = (icon_right - icon_left).min(height);
            let i_rect = Rect::from_min_max(
                pos2(icon_left, outer.center().y - icon_side * 0.5),
                pos2(icon_right, outer.center().y + icon_side * 0.5),
            );
            let e_rect = Rect::from_min_max(pos2(icon_right, outer.top()), pos2(content_right, outer.bottom()));
            (Some(i_rect), e_rect, m.search_icon_text_gap)
        } else {
            let e_rect = Rect::from_min_max(pos2(after_mode_x, outer.top()), pos2(content_right, outer.bottom()));
            let left_pad = if divider_x.is_some() { m.divider_text_gap } else { m.category_left_inset };
            (None, e_rect, left_pad)
        };

        // 4. Inner padded text rect (identical clamping to `inline_search_input_padded`).
        let editor_w = editor_rect.width().max(0.0);
        let text_right_pad = m.trailing_text_inset;
        let total_pad = text_left_pad + text_right_pad;
        let (eff_left, eff_right) = if total_pad > 0.0 && editor_w > 0.0 && total_pad >= editor_w {
            let scale = (editor_w * 0.5 / total_pad).min(1.0);
            (text_left_pad * scale, text_right_pad * scale)
        } else {
            (text_left_pad.min(editor_w), text_right_pad.min(editor_w))
        };
        let text_left = (editor_rect.left() + eff_left).min(editor_rect.right());
        let text_right = (editor_rect.right() - eff_right).max(text_left);
        let text_rect = Rect::from_min_max(pos2(text_left, editor_rect.top()), pos2(text_right, editor_rect.bottom()));

        Self {
            outer,
            mode_rect,
            mode_text_rect,
            chevron_rect,
            divider_x,
            search_icon_rect,
            editor_rect,
            text_rect,
            clear_rect,
            clear_pill_rect,
            clear_icon_rect,
        }
    }
}

/// Integrated leading category/scope dropdown inside [`FilterSearchBar`].
pub struct SearchBarScope<'a> {
    /// Short label shown on the closed trigger segment (for example `"All"`, `"Category"`).
    pub label: &'a str,
    /// Whether the active scope differs from the default resting scope (accents the trigger ink).
    pub active: bool,
    /// Hover tooltip for the scope selector segment.
    pub tooltip: &'a str,
    /// Menu items rendered via [`crate::Menu::button_items`].
    pub items: &'a [crate::Item],
}

impl<'a> SearchBarScope<'a> {
    pub fn new(label: &'a str, items: &'a [crate::Item]) -> Self {
        Self { label, active: false, tooltip: "", items }
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn tooltip(mut self, tooltip: &'a str) -> Self {
        self.tooltip = tooltip;
        self
    }
}

/// Focus-safe autocomplete suggestion popup attached to [`FilterSearchBar`].
pub struct SearchBarSuggestions<'a> {
    /// Stable popup ID (callers may salt by active scope so each scope has independent scroll state).
    pub popup_id: egui::Id,
    /// Suggestion rows rendered via [`crate::PopupList`].
    pub options: &'a [crate::PopupOption<'a>],
    /// Optional per-row kit icon names.
    pub icons: &'a [&'a str],
    /// Footer navigation hint; empty falls back to the default keyboard hint.
    pub hint: &'a str,
    /// Whether the first row starts armed for immediate `Enter`/`Tab` acceptance.
    pub start_armed: bool,
}

impl<'a> SearchBarSuggestions<'a> {
    pub fn new(popup_id: egui::Id, options: &'a [crate::PopupOption<'a>]) -> Self {
        Self { popup_id, options, icons: &[], hint: "", start_armed: false }
    }

    pub fn icons(mut self, icons: &'a [&'a str]) -> Self {
        self.icons = icons;
        self
    }

    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = hint;
        self
    }

    pub fn start_armed(mut self, start_armed: bool) -> Self {
        self.start_armed = start_armed;
        self
    }
}

/// Optional UI-registry target handles published by [`FilterSearchBar`].
#[derive(Clone, Copy, Debug, Default)]
pub struct SearchBarTargets<'a> {
    pub outer: Option<&'a str>,
    pub scope: Option<&'a str>,
    pub input: Option<&'a str>,
    pub clear: Option<&'a str>,
}

/// Interaction output and computed geometry returned by [`FilterSearchBar::show`].
pub struct FilterSearchBarOutput {
    pub response: Response,
    pub layout: SearchBarLayout,
    pub changed: bool,
    pub scope_picked: Option<crate::Item>,
    pub suggestion_picked: Option<usize>,
    pub committed_enter: bool,
    pub backspace_on_empty: bool,
    pub cleared: bool,
}

/// Reusable, domain-agnostic search & filter bar.
///
/// Renders a single unified outer input outline containing an optional leading category/scope
/// dropdown with a subtle vertical divider, an optional leading search icon, a padded single-line
/// text input, a refined vector clear button, and an optional focus-safe [`crate::PopupList`].
pub struct FilterSearchBar<'a> {
    id: egui::Id,
    placeholder: &'a str,
    width: Option<f32>,
    scope: Option<SearchBarScope<'a>>,
    suggestions: Option<SearchBarSuggestions<'a>>,
    show_search_icon: Option<bool>,
    show_clear: Option<bool>,
    clear_tooltip: &'a str,
    input_tooltip: Option<&'a str>,
    request_focus: bool,
    targets: SearchBarTargets<'a>,
}

impl<'a> FilterSearchBar<'a> {
    pub fn new(id: egui::Id, placeholder: &'a str) -> Self {
        Self {
            id,
            placeholder,
            width: None,
            scope: None,
            suggestions: None,
            show_search_icon: None,
            show_clear: None,
            clear_tooltip: "Clear search",
            input_tooltip: None,
            request_focus: false,
            targets: SearchBarTargets::default(),
        }
    }

    /// Explicit bar width in logical points; omitted uses the parent's available width.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// Attach a leading category/scope dropdown and hairline divider.
    pub fn scope(mut self, scope: SearchBarScope<'a>) -> Self {
        self.scope = Some(scope);
        self
    }

    /// Attach a focus-safe suggestion popup managed by [`crate::PopupList`].
    pub fn suggestions(mut self, suggestions: SearchBarSuggestions<'a>) -> Self {
        self.suggestions = Some(suggestions);
        self
    }

    /// Override whether the leading search icon (`"zoom"`) is painted.
    /// Defaults to `true` when no scope selector is present and `false` otherwise.
    pub fn show_search_icon(mut self, show: bool) -> Self {
        self.show_search_icon = Some(show);
        self
    }

    /// Override whether the inline clear button is shown when enabled.
    /// Defaults to `!query.is_empty()`. Pass `true` when active chips or non-default scope can be cleared.
    pub fn show_clear(mut self, show: bool) -> Self {
        self.show_clear = Some(show);
        self
    }

    /// Accessible label and hover tooltip for the clear button.
    pub fn clear_tooltip(mut self, tooltip: &'a str) -> Self {
        self.clear_tooltip = tooltip;
        self
    }

    /// Optional hover tooltip on the text input segment.
    pub fn input_tooltip(mut self, tooltip: &'a str) -> Self {
        self.input_tooltip = Some(tooltip);
        self
    }

    /// Request keyboard focus on the text input on this frame and clear any dismissed popup state.
    pub fn request_focus(mut self, focus: bool) -> Self {
        self.request_focus = focus;
        self
    }

    /// Optional UI-registry targets for automated scenarios.
    pub fn targets(mut self, targets: SearchBarTargets<'a>) -> Self {
        self.targets = targets;
        self
    }

    pub fn show(self, ui: &mut Ui, query: &mut String) -> FilterSearchBarOutput {
        let t = Tokens::get();
        let metrics = SearchBarMetrics::from_tokens(&t);
        let enabled = ui.is_enabled();
        let input_id = self.id;

        if enabled && self.suggestions.is_some() {
            crate::PopupList::prepare_input(ui, input_id);
        }

        let focused = enabled && ui.memory(|m| m.has_focus(input_id));
        let bar_width = self.width.map_or_else(|| dimension(ui.available_width()), dimension);
        let (outer, _) = ui.allocate_exact_size(vec2(bar_width, metrics.height), egui::Sense::hover());

        // Single unified outer search container outline (never a nested box around sub-segments).
        let fill = if enabled { t.input_fill() } else { t.control_fill.gamma_multiply(0.65) };
        let border_color = if focused {
            t.form_primary
        } else if enabled {
            t.control_border
        } else {
            t.control_border.gamma_multiply(0.65)
        };
        let border_stroke = if focused { egui::Stroke::new(1.5, border_color) } else { t.control_border_stroke(border_color) };
        ui.painter().rect(outer, t.control_radius, fill, border_stroke, egui::StrokeKind::Inside);
        if let Some(bevel) = t.borders.bevel {
            bevel.paint(ui.painter(), outer.shrink(1.0), t.control_radius, true, enabled);
        }

        let mode_font = egui::FontId::proportional(t.font_body);
        let mode_label_width = self
            .scope
            .as_ref()
            .map(|scope| ui.painter().layout_no_wrap(scope.label.to_owned(), mode_font.clone(), t.form_ink).size().x);
        let show_search_icon = self.show_search_icon.unwrap_or(self.scope.is_none());
        let show_clear = enabled && self.show_clear.unwrap_or(!query.is_empty());
        let layout = SearchBarLayout::compute(outer, &metrics, mode_label_width, show_search_icon, show_clear);

        if let Some(target) = self.targets.outer {
            solidcraft_ui_registry::publish_target(target, outer);
        }

        // 1. Optional leading category/scope dropdown + vertical hairline divider.
        let mut scope_picked = None;
        if let (Some(scope), Some(mode_rect), Some(mode_text_rect), Some(chevron_rect), Some(divider_x)) =
            (self.scope, layout.mode_rect, layout.mode_text_rect, layout.chevron_rect, layout.divider_x)
        {
            let mode_id = input_id.with("scope_btn");
            let mode_sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
            let mode_resp = ui.interact(mode_rect, mode_id, mode_sense);
            if enabled && mode_resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let mode_open = enabled && crate::Menu::response_is_open(&mode_resp);
            if ui.is_rect_visible(mode_rect) {
                let inner_r = t.control_radius.saturating_sub(1);
                let left_corners = egui::CornerRadius { nw: inner_r, sw: inner_r, ne: 0, se: 0 };
                if enabled && (mode_resp.hovered() || mode_open) {
                    let hi = Rect::from_min_max(
                        pos2((mode_rect.left() + 1.0).min(mode_rect.right()), (mode_rect.top() + 1.0).min(mode_rect.bottom())),
                        pos2(mode_rect.right(), (mode_rect.bottom() - 1.0).max(mode_rect.top())),
                    );
                    ui.painter().rect_filled(hi, left_corners, t.hover);
                }
                if enabled && mode_resp.has_focus() {
                    ui.painter().rect_stroke(
                        mode_rect.shrink(1.0),
                        left_corners,
                        egui::Stroke::new(1.5, t.form_primary),
                        egui::StrokeKind::Inside,
                    );
                }
                let ink = if !enabled {
                    t.form_dim.gamma_multiply(0.65)
                } else if scope.active || mode_open {
                    t.form_primary
                } else {
                    t.form_ink
                };
                let chevron_ink = if !enabled {
                    t.form_dim.gamma_multiply(0.65)
                } else if scope.active || mode_open {
                    t.form_primary
                } else {
                    t.form_dim
                };
                crate::text::paint_text(ui, mode_text_rect, scope.label, mode_font, ink, false);
                crate::dropdown_indicator(ui.painter(), chevron_rect, chevron_ink);

                // Subtle vertically centered hairline divider, half-pixel snapped.
                let ppp = ui.ctx().pixels_per_point().max(0.5);
                let x = ((divider_x * ppp).floor() + 0.5) / ppp;
                let div_top = (outer.top() + metrics.divider_inset_y).min(outer.center().y);
                let div_bottom = (outer.bottom() - metrics.divider_inset_y).max(outer.center().y);
                let div_color = if enabled { t.border.gamma_multiply(0.85) } else { t.border.gamma_multiply(0.5) };
                ui.painter().vline(x, div_top..=div_bottom, egui::Stroke::new(metrics.divider_width, div_color));
            }
            mode_resp.widget_info(|| {
                let accessible = if scope.tooltip.is_empty() { scope.label } else { scope.tooltip };
                let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, accessible);
                info.current_text_value = Some(scope.label.to_owned());
                info
            });
            if let Some(target) = self.targets.scope {
                solidcraft_ui_registry::publish_target(target, mode_rect);
            }
            let mode_resp = if scope.tooltip.is_empty() { mode_resp } else { mode_resp.backing_on_hover_text(scope.tooltip) };
            if enabled {
                scope_picked = crate::Menu::button_items(&mode_resp, scope.items);
                if scope_picked.is_some() {
                    crate::PopupList::clear_dismissed(ui.ctx(), input_id);
                }
            }
        }

        // 2. Optional leading search icon.
        let mut focus_from_icon = false;
        if let Some(icon_rect) = layout.search_icon_rect {
            let icon_strip_left = layout.divider_x.map_or(outer.left(), |x| (x + metrics.divider_width).min(layout.editor_rect.left()));
            let icon_strip = Rect::from_min_max(pos2(icon_strip_left, outer.top()), pos2(layout.editor_rect.left(), outer.bottom()));
            if icon_strip.width() > 0.0 && icon_strip.height() > 0.0 {
                let icon_sense = if enabled { egui::Sense::CLICK } else { egui::Sense::hover() };
                let icon_resp = ui.interact(icon_strip, input_id.with("search_icon"), icon_sense);
                if enabled {
                    if icon_resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                    }
                    if icon_resp.is_pointer_button_down_on() || icon_resp.clicked() {
                        focus_from_icon = true;
                    }
                }
            }
            if ui.is_rect_visible(icon_rect) {
                let icon_ink = if enabled { t.form_dim } else { t.form_dim.gamma_multiply(0.6) };
                crate::icons::paint_ink(ui.painter(), icon_rect, "zoom", icon_ink);
            }
        }

        // 3. Padded inline text input segment.
        let was_empty = query.is_empty();
        let left_pad = (layout.text_rect.left() - layout.editor_rect.left()).max(0.0);
        let right_pad = (layout.editor_rect.right() - layout.text_rect.right()).max(0.0);
        let response = crate::fields::inline_search_input_padded(ui, layout.editor_rect, input_id, query, self.placeholder, left_pad, right_pad);
        if enabled && (self.request_focus || focus_from_icon) {
            crate::PopupList::clear_dismissed(ui.ctx(), input_id);
            response.request_focus();
            ui.ctx().request_repaint();
        }
        if let Some(target) = self.targets.input {
            solidcraft_ui_registry::publish_target(target, layout.editor_rect);
        }
        let mut changed = response.changed();

        // 4. Optional focus-safe suggestion popup.
        let mut suggestion_picked = None;
        if enabled && let Some(sug) = self.suggestions {
            let current_text = query.clone();
            suggestion_picked = crate::PopupList::new(sug.popup_id, outer, &current_text, sug.options)
                .icons(sug.icons)
                .hint(sug.hint)
                .start_armed(sug.start_armed)
                .editor_id(input_id)
                .show(ui, &response);
        }

        let committed_enter = enabled
            && suggestion_picked.is_none()
            && (response.has_focus() || response.lost_focus())
            && ui.input(|i| {
                i.raw.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, modifiers, .. }
                            if modifiers.matches_logically(egui::Modifiers::NONE)
                    )
                })
            });

        let backspace_on_empty = enabled
            && suggestion_picked.is_none()
            && response.has_focus()
            && was_empty
            && query.is_empty()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace));

        let response = if let Some(tip) = self.input_tooltip { response.backing_on_hover_text(tip) } else { response };

        // 5. Optional refined inline clear button (`14×14 pt` crisp vector cross inside `28–30 pt` hit target).
        let mut cleared = false;
        if let (Some(clear_rect), Some(pill_rect), Some(icon_rect)) = (layout.clear_rect, layout.clear_pill_rect, layout.clear_icon_rect) {
            let clear_id = input_id.with("clear_btn");
            let clear_resp = ui.interact(clear_rect, clear_id, egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            if ui.is_rect_visible(clear_rect) {
                let hot = clear_resp.hovered() || clear_resp.has_focus();
                let pressed = clear_resp.is_pointer_button_down_on();
                let pill_r = t.control_radius.saturating_sub(1);
                if pressed {
                    ui.painter().rect_filled(pill_rect, pill_r, t.selected_bg);
                } else if clear_resp.hovered() {
                    ui.painter().rect_filled(pill_rect, pill_r, t.hover);
                }
                if clear_resp.has_focus() {
                    ui.painter().rect_stroke(pill_rect, pill_r, egui::Stroke::new(1.5, t.form_primary), egui::StrokeKind::Inside);
                }
                let ink = if pressed {
                    crate::layout::ink_on(&t, t.selected_bg, t.form_primary, 3.0)
                } else if hot {
                    t.form_ink
                } else {
                    t.form_dim
                };
                crate::icons::glyphs::cross(ui.painter(), icon_rect, egui::Stroke::new(metrics.clear_icon_stroke, ink));
            }
            let tip = if self.clear_tooltip.is_empty() { "Clear search" } else { self.clear_tooltip };
            clear_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
            if let Some(target) = self.targets.clear {
                solidcraft_ui_registry::publish_target(target, clear_rect);
            }
            let clear_resp = clear_resp.backing_on_hover_text(tip);
            if clear_resp.clicked() {
                cleared = true;
                changed = true;
                query.clear();
                crate::PopupList::clear_dismissed(ui.ctx(), input_id);
                response.request_focus();
            }
        }

        FilterSearchBarOutput {
            response,
            layout,
            changed,
            scope_picked,
            suggestion_picked,
            committed_enter,
            backspace_on_empty,
            cleared,
        }
    }
}

/// One removable filter chip entry inside [`FilterChipStrip`].
pub struct FilterChipItem<'a> {
    pub label: &'a str,
    pub selected: bool,
    pub middle_elide: bool,
    pub max_width: Option<f32>,
    pub tooltip: Option<&'a str>,
    pub target: Option<&'a str>,
}

impl<'a> FilterChipItem<'a> {
    pub fn new(label: &'a str) -> Self {
        Self { label, selected: false, middle_elide: false, max_width: None, tooltip: None, target: None }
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
}

/// Optional match-mode toggle chip rendered inside [`FilterChipStrip`] (e.g. `"Match all"` / `"Match any"`).
pub struct FilterStripToggle<'a> {
    pub label: &'a str,
    pub active: bool,
    pub tooltip: Option<&'a str>,
    pub target: Option<&'a str>,
}

impl<'a> FilterStripToggle<'a> {
    pub fn new(label: &'a str, active: bool) -> Self {
        Self { label, active, tooltip: None, target: None }
    }

    pub fn tooltip(mut self, tooltip: &'a str) -> Self {
        self.tooltip = Some(tooltip);
        self
    }

    pub fn target(mut self, target: &'a str) -> Self {
        self.target = Some(target);
        self
    }
}

/// Interaction output from [`FilterChipStrip::show`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FilterChipStripOutput {
    /// Index into `chips` of the removable chip clicked this frame, if any.
    pub removed: Option<usize>,
    /// Whether the optional toggle chip was clicked.
    pub toggled: bool,
    /// Whether the optional clear-all action chip was clicked.
    pub cleared_all: bool,
    /// Whether any chips were rendered (`false` guarantees 0 pt allocated height).
    pub visible: bool,
}

/// Wrapping strip of removable filter chips, an optional mode toggle, and an optional clear-all
/// action. Allocates strictly 0 pt height when `chips` is empty.
pub struct FilterChipStrip<'a> {
    chips: &'a [FilterChipItem<'a>],
    toggle: Option<FilterStripToggle<'a>>,
    clear_all: Option<&'a str>,
    clear_all_target: Option<&'a str>,
}

impl<'a> FilterChipStrip<'a> {
    pub fn new(chips: &'a [FilterChipItem<'a>]) -> Self {
        Self { chips, toggle: None, clear_all: None, clear_all_target: None }
    }

    pub fn toggle(mut self, toggle: FilterStripToggle<'a>) -> Self {
        self.toggle = Some(toggle);
        self
    }

    pub fn clear_all(mut self, label: &'a str) -> Self {
        self.clear_all = Some(label);
        self
    }

    pub fn clear_all_target(mut self, target: &'a str) -> Self {
        self.clear_all_target = Some(target);
        self
    }

    pub fn show(self, ui: &mut Ui) -> FilterChipStripOutput {
        if self.chips.is_empty() {
            return FilterChipStripOutput::default();
        }
        let t = Tokens::get();
        let mut out = FilterChipStripOutput { visible: true, ..Default::default() };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(t.space_4, t.space_4);
            if let Some(toggle) = self.toggle {
                let mut chip = crate::Chip::action(toggle.label).selected(toggle.active);
                if let Some(tip) = toggle.tooltip {
                    chip = chip.tooltip(tip);
                }
                if let Some(target) = toggle.target {
                    chip = chip.target(target);
                }
                if chip.show(ui).clicked() {
                    out.toggled = true;
                }
            }
            for (index, item) in self.chips.iter().enumerate() {
                let mut chip = crate::Chip::removable(item.label).selected(item.selected).middle_elide(item.middle_elide);
                if let Some(max_w) = item.max_width {
                    chip = chip.max_width(max_w);
                }
                if let Some(tip) = item.tooltip {
                    chip = chip.tooltip(tip);
                }
                if let Some(target) = item.target {
                    chip = chip.target(target);
                }
                let resp = chip.show(ui);
                if resp.clicked() && out.removed.is_none() {
                    out.removed = Some(index);
                }
            }
            if let Some(clear_label) = self.clear_all {
                let mut chip = crate::Chip::action(clear_label);
                if let Some(target) = self.clear_all_target {
                    chip = chip.target(target);
                }
                if chip.show(ui).clicked() {
                    out.cleared_all = true;
                }
            }
        });
        out
    }
}

#[cfg(test)]
#[path = "filter_bar_tests.rs"]
mod tests;
