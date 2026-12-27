//! Actions elements for dense cards; see `docs/ui-kit.md` for tokens and usage.
use super::metrics::*;
use crate::BackingTooltipExt as _;
use crate::type_face::RichTextExt as _;
use egui::{Response, RichText, Ui, vec2};
use solidcraft_theme::Tokens;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Action {
    #[default]
    None,
    Ok,
    Cancel,
    Apply,
}

/// Reorder actions are directional navigation, not disclosures.
pub const MOVE_UP: &str = "▲";
pub const MOVE_DOWN: &str = "▼";

/// Every enabled button shows the pointing hand on hover, as the application's other clickable
/// chrome does. A disabled button stays inert and keeps the arrow.
fn pointer_on_hover(ui: &Ui, response: &Response) {
    if response.enabled() && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

#[derive(Clone, Copy)]
enum ButtonTone {
    Normal,
    Primary,
    Danger,
    DangerOutlined,
    Selected,
    Ghost,
}

struct ButtonAppearance {
    fill: egui::Color32,
    ink: egui::Color32,
    stroke: egui::Stroke,
}

/// Use the theme's hover/selection surfaces for secondary actions. Accent actions retain their
/// colour, with shades mixed from theme tokens rather than a separate hard-coded palette.
fn button_appearance(ui: &Ui, response: Option<&Response>, tone: ButtonTone) -> ButtonAppearance {
    let t = Tokens::get();
    let enabled = ui.is_enabled();
    let hovered = enabled && response.is_some_and(Response::hovered);
    let focused = enabled && response.is_some_and(Response::has_focus);
    let pressed = enabled
        && response.is_some_and(|r| {
            (r.is_pointer_button_down_on() && r.contains_pointer())
                || (r.has_focus() && ui.input(|i| i.key_down(egui::Key::Space) || i.key_down(egui::Key::Enter)))
        });
    let bevel = t.borders.bevel.is_some();
    let accented = matches!(tone, ButtonTone::Danger) || (!bevel && matches!(tone, ButtonTone::Primary | ButtonTone::Selected));
    let (mut fill, mut ink) = match tone {
        ButtonTone::Primary | ButtonTone::Selected if bevel => (t.control_fill, t.form_ink),
        ButtonTone::Primary => (t.form_primary_fill, t.on_accent),
        ButtonTone::Danger => (t.form_error, t.on_accent),
        ButtonTone::DangerOutlined => (t.control_fill, t.form_error),
        ButtonTone::Selected => selected_button_palette(&t),
        ButtonTone::Normal | ButtonTone::Ghost => (t.control_fill, t.form_ink),
    };
    // A primary action keeps the theme's on-accent ink when a slightly deeper accent lets it read
    // (white on Dark's blue rather than black on it); such a fill darkens on hover and press.
    let deepened = match solidcraft_theme::deepened_for(ink, fill) {
        Some(deeper) if accented && matches!(tone, ButtonTone::Primary) && deeper != fill => {
            fill = deeper;
            true
        }
        _ => false,
    };
    if enabled {
        if accented {
            let amount = if pressed {
                0.24
            } else if hovered {
                0.12
            } else {
                0.0
            };
            fill = if deepened { solidcraft_theme::darkened(fill, amount) } else { fill.lerp_to_gamma(t.form_ink, amount) };
        } else if pressed {
            (fill, ink) = (t.selected_bg, t.selected_ink);
            // Some built-in themes share their hover and selection colours.
            if fill == t.hover || fill == t.control_fill {
                fill = fill.lerp_to_gamma(t.form_ink, 0.24);
            }
        } else if hovered {
            fill = if t.hover == t.control_fill { t.hover.lerp_to_gamma(t.form_ink, 0.12) } else { t.hover };
        }
        if matches!(tone, ButtonTone::Ghost) && (hovered || pressed || focused) {
            ink = if pressed { t.form_primary.lerp_to_gamma(t.form_ink, 0.24) } else { t.form_primary };
        } else if solidcraft_theme::contrast_ratio(ink, fill) < 4.5 {
            // Custom themes can use a light accent with light on-accent text. Select a readable
            // foreground from that same theme for each interaction shade.
            ink = [t.form_ink, t.on_accent, t.tab_on_fill_dark].into_iter().fold(ink, |best, candidate| {
                if solidcraft_theme::contrast_ratio(candidate, fill) > solidcraft_theme::contrast_ratio(best, fill) { candidate } else { best }
            });
        }
    }
    if !enabled {
        ink = t.form_dim;
    }
    let stroke = if focused || hovered || pressed || matches!(tone, ButtonTone::Selected) {
        t.control_border_stroke(t.form_primary)
    } else if matches!(tone, ButtonTone::DangerOutlined) {
        t.control_border_stroke(t.form_error)
    } else if matches!(tone, ButtonTone::Primary | ButtonTone::Danger) {
        t.control_border_stroke(fill)
    } else {
        t.control_border_stroke(t.control_border)
    };
    ButtonAppearance { fill, ink, stroke }
}

/// Fill, ink and border of a normal button in the response's current state, for controls
/// that paint their own content (icon plus label) but must read as the kit's buttons.
pub(super) fn normal_button_look(ui: &Ui, response: &Response) -> (egui::Color32, egui::Color32, egui::Stroke) {
    let look = button_appearance(ui, Some(response), ButtonTone::Normal);
    (look.fill, look.ink, look.stroke)
}

fn styled_button(ui: &Ui, label: egui::WidgetText, tone: ButtonTone) -> egui::Button<'static> {
    // Match egui's own Button lookup: its previous rectangle is hit-tested with this frame's
    // input before allocation. No extra UI scope or widget changes the button's identity.
    let response = ui.ctx().read_response(ui.next_auto_id());
    let mut appearance = button_appearance(ui, response.as_ref(), tone);
    if Tokens::get().borders.bevel.is_none() && !matches!(tone, ButtonTone::Selected) {
        // Native button padding already accounts for this state's border. Preserve its width
        // when changing the colour, or buttons outside a form grow and make toast actions wrap.
        let state = response.as_ref().map(Response::widget_state).unwrap_or_default();
        appearance.stroke.width = ui.style().visuals.widgets.state(state).bg_stroke.width;
    }
    egui::Button::new(label.color(appearance.ink)).fill(appearance.fill).stroke(appearance.stroke)
}

/// Icon action inside an existing rectangle. Tokens: `form_icon_inset, text, text_dim; icon palette`.
pub fn icon_button_at(ui: &mut Ui, rect: egui::Rect, icon: &str, label: &str) -> Response {
    icon_button_colored(ui, rect, icon, label, None)
}

/// [`icon_button_at`] that stays lit while `on`: the selected fill behind its icon, and it reports
/// itself selected (`on`) to screen readers, like a toggle in a toolbar. Tokens: icon button
/// tokens; `selected_bg, selected_ink`.
pub fn icon_toggle_at(ui: &mut Ui, rect: egui::Rect, icon: &str, label: &str, on: bool) -> Response {
    let id = ui.make_persistent_id(("icon_toggle", icon, label));
    icon_button_with_state(ui, id, rect, icon, label, None, IconPresentation::Normal, Some(on))
}

/// What [`filter_button_at`] drew: the button, its badge (when something is picked) and what the
/// open list's `add` returned.
pub struct FilterButton<R> {
    pub response: Response,
    pub badge: Option<egui::Rect>,
    pub inner: Option<R>,
}

/// A filter's icon button inside `rect`: it opens a list of choices that stays open for clicks
/// inside it (as `add_column_button`'s), and a badge at its corner counts the `picked` choices.
/// Tokens: icon button tokens; `accent, on_accent, font_small, space_4`.
pub fn filter_button_at<R>(ui: &mut Ui, rect: egui::Rect, icon: &str, label: &str, picked: usize, add: impl FnOnce(&mut Ui) -> R) -> FilterButton<R> {
    let t = Tokens::get();
    let response = icon_button_at(ui, rect, icon, label);
    let badge = (picked > 0).then(|| {
        let galley = ui.painter().layout_no_wrap(picked.to_string(), egui::FontId::proportional(t.font_small), t.on_accent);
        let size = vec2((galley.size().x + t.space_4).max(galley.size().y), galley.size().y);
        let badge = egui::Rect::from_min_size(egui::pos2(rect.right() - size.x, rect.top()), size);
        ui.painter().rect_filled(badge, size.y / 2.0, t.accent);
        ui.painter().galley(crate::text::centred_in(ui.painter(), &galley, badge.center()), galley, t.on_accent);
        badge
    });
    let popup = crate::Container::new(ui.ctx(), crate::Surface::Popup).menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let open = popup.is_open();
    let inner = popup.show(|ui| crate::scope(ui, add)).map(|r| r.inner);
    if open {
        ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    }
    FilterButton { response, badge, inner }
}

/// Quiet secondary action: a small, muted glyph with the normal full-size hit target.
pub fn quiet_icon_button_at(ui: &mut Ui, rect: egui::Rect, icon: &str, label: &str) -> Response {
    icon_button_presentation(ui, rect, icon, label, None, IconPresentation::Quiet)
}

/// A 22-point glyph that brightens without painting a hover background.
pub fn bare_icon_button_at(ui: &mut Ui, rect: egui::Rect, icon: &str, label: &str) -> Response {
    icon_button_presentation(ui, rect, icon, label, None, IconPresentation::Bare)
}

/// Directional counterpart of an existing master, with the same hit target and accessibility.
pub fn mirrored_icon_button_at(ui: &mut Ui, rect: egui::Rect, icon: &str, label: &str) -> Response {
    icon_button_presentation(ui, rect, icon, label, None, IconPresentation::Mirrored)
}

pub fn icon_button_colored(ui: &mut Ui, rect: egui::Rect, icon: &str, label: &str, ink: Option<egui::Color32>) -> Response {
    icon_button_presentation(ui, rect, icon, label, ink, IconPresentation::Normal)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IconPresentation {
    Normal,
    Mirrored,
    Quiet,
    Bare,
}

fn icon_button_presentation(
    ui: &mut Ui,
    rect: egui::Rect,
    icon: &str,
    label: &str,
    ink: Option<egui::Color32>,
    presentation: IconPresentation,
) -> Response {
    let id = ui.make_persistent_id(("icon_button", icon, label));
    icon_button_with_id(ui, id, rect, icon, label, ink, presentation)
}

pub(super) fn quiet_icon_button_with_id(ui: &mut Ui, id: egui::Id, rect: egui::Rect, icon: &str, label: &str) -> Response {
    icon_button_with_id(ui, id, rect, icon, label, None, IconPresentation::Quiet)
}

fn icon_button_with_id(
    ui: &mut Ui,
    id: egui::Id,
    rect: egui::Rect,
    icon: &str,
    label: &str,
    ink: Option<egui::Color32>,
    presentation: IconPresentation,
) -> Response {
    icon_button_with_state(ui, id, rect, icon, label, ink, presentation, None)
}

/// An icon button; with `on` given, a toggle that paints and reports its state.
#[allow(clippy::too_many_arguments)]
fn icon_button_with_state(
    ui: &mut Ui,
    id: egui::Id,
    rect: egui::Rect,
    icon: &str,
    label: &str,
    ink: Option<egui::Color32>,
    presentation: IconPresentation,
    on: Option<bool>,
) -> Response {
    let t = Tokens::get();
    let response = ui.interact(rect, id, egui::Sense::click());
    // A pointer click is the action. Holding the keyboard on the icon made the next
    // shortcut look like typing, so Isolate did nothing after Select (#33830).
    // Enter or Space on an icon that already has the keyboard still keeps it, so Tab
    // continues from that icon.
    if response.clicked_by(egui::PointerButton::Primary) {
        ui.memory_mut(|memory| {
            if let Some(focused) = memory.focused() {
                memory.surrender_focus(focused);
            }
        });
    }
    let lit = on == Some(true);
    if lit {
        ui.painter().rect_filled(rect, t.control_radius, t.selected_bg);
    } else if response.hovered() && presentation != IconPresentation::Bare {
        ui.painter().rect_filled(rect, t.control_radius, t.hover);
    }
    let paint = if presentation == IconPresentation::Mirrored { crate::icons::paint_ink_mirrored } else { crate::icons::paint_ink };
    paint(
        ui.painter(),
        match presentation {
            IconPresentation::Bare => egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(22.0_f32.min(rect.width()).min(rect.height()))),
            IconPresentation::Quiet => egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(t.space_12)),
            _ => rect.shrink(t.form_icon_inset),
        },
        icon,
        ink.unwrap_or(if lit {
            t.selected_ink
        } else if response.hovered() || response.has_focus() {
            t.form_ink
        } else if presentation == IconPresentation::Quiet {
            t.form_dim.lerp_to_gamma(t.control_fill, 0.35)
        } else {
            t.form_dim
        }),
    );
    match on {
        Some(on) => response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, solidcraft_ui_text::tr_label(label))),
        None => response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), solidcraft_ui_text::tr_label(label))),
    }
    pointer_on_hover(ui, &response);
    response.backing_on_hover_text(solidcraft_ui_text::tr_label(label))
}

/// Plain secondary text action, sharing the kit's normal hit height and typography.
pub fn text_button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    let t = Tokens::get();
    let response = ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).size(t.font_label).color(t.form_ink)).frame(false).min_size(vec2(0.0, t.control_height)),
    );
    solidcraft_ui_registry::publish_target(&format!("dialog:action:{label}"), response.rect);
    response
}

/// Frameless name action bounded to a row's available width. The complete name remains
/// available to assistive technology and in its tooltip; only keyboard focus draws a ring.
pub fn text_button_bounded(ui: &mut Ui, label: &str, enabled: bool, width: f32) -> Response {
    let t = Tokens::get();
    let width = dimension(width).min(ui.available_width().max(0.0));
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            ui.spacing_mut().button_padding.x = 0.0;
            ui.add_sized(
                vec2(width, t.control_height),
                egui::Button::new((RichText::new(label).size(t.font_label).color(t.form_ink), egui::Atom::grow()))
                    .frame(false)
                    .gap(0.0)
                    .truncate()
                    .min_size(vec2(0.0, t.control_height)),
            )
        })
        .inner;
    if response.is_pointer_button_down_on() || response.clicked_by(egui::PointerButton::Primary) {
        response.surrender_focus();
    }
    if response.hovered() {
        ui.painter().hline(response.rect.x_range(), response.rect.bottom() - t.space_4, egui::Stroke::new(t.space_2 * 0.5, t.form_ink));
    }
    if response.has_focus() {
        ui.painter().add(native_button_focus(ui, &response, response.rect));
    }
    pointer_on_hover(ui, &response);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled() && enabled, label));
    solidcraft_ui_registry::publish_target(&format!("dialog:action:{label}"), response.rect);
    response.backing_on_hover_text(label)
}

/// Esc cancels; unowned Enter submits only when valid. Tokens: `none`.
pub fn keyboard(ctx: &egui::Context, ok_enabled: bool) -> Action {
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        Action::Cancel
    } else if ok_enabled && ctx.memory(|m| m.focused().is_none()) && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
        Action::Ok
    } else {
        Action::None
    }
}

/// First-letter accelerators (#9841): a typed character answers the visible button whose
/// translated label starts with it. The match is on the typed glyph (`Event::Text`), not the
/// physical key, so it works on any keyboard layout, and on the label after translation, so a
/// German dialog answers N, A and S. Ambiguous letters do nothing; a matched but disabled
/// button still swallows the key so it cannot reach the app behind the dialog. A focused text
/// editor keeps the keystroke, as with Enter in [`keyboard`]. The host's preference gates the
/// whole accelerator ([`super::set_dialog_mnemonics`]); this runs only when it is on.
pub(super) fn first_letter_action(ctx: &egui::Context, candidates: &[(Action, &str, bool)]) -> Action {
    if ctx.memory(|m| m.focused().is_some()) {
        return Action::None;
    }
    ctx.input_mut(|i| {
        let hit = i.events.iter().enumerate().find_map(|(index, event)| match event {
            egui::Event::Text(text) => {
                let mut letters = text.chars();
                let (Some(ch), None) = (letters.next(), letters.next()) else {
                    return None;
                };
                let mut matches = candidates.iter().filter(|(_, label, _)| {
                    solidcraft_ui_text::tr_label(label).trim().chars().next().is_some_and(|first| first.to_lowercase().eq(ch.to_lowercase()))
                });
                let (action, live) = match (matches.next(), matches.next()) {
                    (Some((action, _, live)), None) => (*action, *live),
                    _ => return None,
                };
                Some((index, action, live))
            }
            _ => None,
        });
        if let Some((index, action, live)) = hit {
            i.events.remove(index);
            return if live { action } else { Action::None };
        }
        Action::None
    })
}

/// Pinned actions with optional Apply, compute status and keyboard selection mark.
#[derive(Default)]
pub struct Footer<'a> {
    pub apply: Option<&'a str>,
    pub status: Option<&'a str>,
    pub selected: Option<Action>,
    pub danger: bool,
    pub confirm: bool,
    /// Parent surface corners; the footer inherits only its two bottom corners.
    pub corners: Option<egui::CornerRadius>,
    pub secondary_left: bool,
    /// Nothing to apply yet (nothing changed since the dialog opened or since the last Apply):
    /// Apply is drawn and reported disabled, and clicking it does nothing (#8561).
    pub nothing_to_apply: bool,
    /// Leave the rule on top of the band out: a section directly above shares the band's fill
    /// and draws the one rule that opens the whole pinned area.
    pub no_rule: bool,
}

pub fn footer(ui: &mut Ui, ok_label: &str, cancel_label: &str, ok_enabled: bool, options: Footer<'_>) -> Action {
    footer_with_left(ui, ok_label, cancel_label, ok_enabled, options, |_| {})
}

fn footer_labels<'a>(ok: &'a str, cancel: &'a str, apply: Option<&'a str>) -> impl Iterator<Item = (&'a str, Action)> {
    [(ok, Action::Ok), (apply.unwrap_or(""), Action::Apply), (cancel, Action::Cancel)].into_iter().filter(|(label, _)| !label.is_empty())
}

fn action_button_space(primary: bool, tokens: &Tokens) -> (f32, f32) {
    if primary { (tokens.space_16, tokens.space_24 * 3.0) } else { (tokens.space_12, 0.0) }
}

/// The footer width a tool card's one row of translated actions needs: the buttons, the side
/// insets and the busy spinner's slot beside them (#29323). OK is measured in its bold face, so
/// the width does not change when the inputs become valid.
pub(super) fn footer_row_width(ui: &Ui, ok: &str, cancel: &str, apply: Option<&str>) -> f32 {
    let t = Tokens::get();
    let buttons = footer_labels(ok, cancel, apply)
        .map(|(label, action)| {
            let primary = action == Action::Ok;
            let (padding, min_width) = action_button_space(primary, &t);
            let font = if primary { crate::type_face::bold(t.font_label) } else { egui::FontId::proportional(t.font_label) };
            let size = ui.painter().layout_no_wrap(solidcraft_ui_text::tr_label(label).to_owned(), font, t.form_ink).size();
            (size.x.ceil() + padding * 2.0).max(min_width)
        })
        .sum::<f32>();
    let gaps = (footer_labels(ok, cancel, apply).count().saturating_sub(1) as f32) * t.space_6;
    buttons + gaps + t.space_12 * 2.0 + t.space_16 + t.space_8
}

/// The height of a stacked footer when the translated labels do not fit in one row.
/// Measure before laying out the scrollable body so the footer always has its own space.
pub(super) fn stacked_footer_height(ui: &Ui, ok: &str, cancel: &str, apply: Option<&str>, valid: bool) -> Option<f32> {
    let t = Tokens::get();
    let width = (dimension(ui.available_width()) - t.space_12 * 2.0).max(0.0);
    let labels = footer_labels(ok, cancel, apply);
    let font = |action| {
        if action == Action::Ok && valid { crate::type_face::bold(t.font_label) } else { egui::FontId::proportional(t.font_label) }
    };
    let gaps = (footer_labels(ok, cancel, apply).count().saturating_sub(1) as f32) * t.space_6;
    let normal_width = labels
        .map(|(label, action)| {
            let (padding, min_width) = action_button_space(action == Action::Ok, &t);
            let size = ui.painter().layout_no_wrap(solidcraft_ui_text::tr_label(label).to_owned(), font(action), t.form_ink).size();
            (size.x.ceil() + padding * 2.0).max(min_width)
        })
        .sum::<f32>()
        + gaps;
    if normal_width <= width {
        return None;
    }
    let buttons = footer_labels(ok, cancel, apply)
        .map(|(label, action)| {
            let (padding, _) = action_button_space(action == Action::Ok, &t);
            let wrap_at = width - padding.min(width / 8.0).floor() * 2.0;
            let size = ui.painter().layout(solidcraft_ui_text::tr_label(label).to_owned(), font(action), t.form_ink, wrap_at).size();
            size.y.ceil().max(t.form_button_height).max(ui.spacing().interact_size.y)
        })
        .sum::<f32>();
    Some(t.form_footer_height - t.form_button_height + buttons + gaps)
}

/// Pinned actions with custom content at the left. The left slot is clipped to the space
/// remaining beside the normal actions; icon-label buttons truncate to that width.
pub fn footer_with_left(
    ui: &mut Ui,
    ok_label: &str,
    cancel_label: &str,
    ok_enabled: bool,
    options: Footer<'_>,
    left: impl FnOnce(&mut Ui),
) -> Action {
    draw_footer(ui, ok_label, cancel_label, ok_enabled, options, None, left)
}

pub(super) fn draw_footer(
    ui: &mut Ui,
    ok_label: &str,
    cancel_label: &str,
    ok_enabled: bool,
    options: Footer<'_>,
    stacked_height: Option<f32>,
    left: impl FnOnce(&mut Ui),
) -> Action {
    let Footer { apply: apply_label, status, selected, danger, confirm, corners, secondary_left, nothing_to_apply, no_rule } = options;
    let t = Tokens::get();
    let valid = ok_enabled;
    let ok_enabled = valid && !ok_label.is_empty();
    // The footer is a full-width band (the card has no margin of its own): its own fill, a rule
    // on top, and the buttons right-aligned with 10 pt above/below and 12 pt at the sides.
    let height = stacked_height.unwrap_or(t.form_footer_height) + if confirm { t.space_4 } else { 0.0 };
    let (band, _) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), height), egui::Sense::hover());
    let corners = corners.unwrap_or(egui::CornerRadius::same(t.radius_xl));
    ui.painter().rect_filled(
        band,
        egui::CornerRadius { nw: 0, ne: 0, sw: corners.sw.saturating_sub(1), se: corners.se.saturating_sub(1) },
        t.dialog_footer,
    );
    if !no_rule {
        t.secondary_hline(ui.painter(), band.x_range(), band.top(), t.dialog_rule);
    }
    crate::container::remember_dialog_footer(ui, band);
    solidcraft_ui_registry::publish_rect("dialog:footer", band);
    solidcraft_ui_registry::publish_count("dialog:ok:enabled", f64::from(ok_enabled && ui.is_enabled()));
    let stacked = stacked_height.is_some();
    let inset = if stacked { t.space_12.min(band.width() / 2.0) } else { t.space_12 };
    let inner = band.shrink2(vec2(inset, t.space_10));
    solidcraft_ui_registry::publish_rect("dialog:footer:actions", inner);
    let mut action = if ui.is_enabled() { keyboard(ui.ctx(), ok_enabled) } else { Action::None };
    let look = ActionLook::new(ok_enabled, valid && !nothing_to_apply, selected, danger);
    if apply_label.is_some() {
        let live = if confirm { !nothing_to_apply } else { look.live(Action::Apply) };
        solidcraft_ui_registry::publish_count("dialog:apply:enabled", f64::from(live && ui.is_enabled()));
    }
    let mut actions_left = inner.right();
    let layout = if stacked { egui::Layout::top_down(egui::Align::Max) } else { egui::Layout::right_to_left(egui::Align::Center) };
    let row = ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        ui.with_layout(layout, |ui| {
            ui.spacing_mut().item_spacing.x = t.space_6;
            if stacked {
                ui.spacing_mut().item_spacing.y = t.space_6;
            }
            for (label, kind) in footer_labels(ok_label, cancel_label, apply_label.filter(|_| !confirm && !secondary_left)) {
                let (mut padding, mut min_width) = action_button_space(look.primary(kind), &t);
                if stacked {
                    padding = padding.min(inner.width() / 8.0).floor();
                    min_width = min_width.min(inner.width());
                }
                let response = action_button(ui, label, kind, &look, padding, min_width, stacked);
                actions_left = actions_left.min(response.rect.left());
                if response.clicked() {
                    action = kind;
                }
            }
        });
    });
    let left_rect = egui::Rect::from_min_max(inner.min, egui::pos2((actions_left - t.space_8).max(inner.left()), inner.bottom()));
    ui.scope_builder(egui::UiBuilder::new().max_rect(left_rect).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        if let Some(label) = apply_label.filter(|_| confirm || secondary_left) {
            let marked = selected == Some(Action::Apply);
            let tone = if !secondary_left {
                ButtonTone::Ghost
            } else if marked {
                ButtonTone::Selected
            } else {
                ButtonTone::Normal
            };
            // A confirmation's third choice (Don't Save, Keep) never waited for OK's inputs.
            let response = ui.add_enabled(!nothing_to_apply, |ui: &mut Ui| {
                let mut button = styled_button(ui, solidcraft_ui_text::tr_label(label).into(), tone)
                    .frame(secondary_left)
                    .selected(marked)
                    .min_size(vec2(0.0, t.form_button_height));
                if secondary_left {
                    ui.spacing_mut().button_padding = vec2(t.space_12, 0.0);
                    button = button.corner_radius(t.control_radius);
                }
                ui.add(button)
            });
            pointer_on_hover(ui, &response);
            solidcraft_ui_registry::publish_target("dialog:apply", response.rect);
            solidcraft_ui_registry::publish_handle(&format!("dialog:{label}"), response.rect.center());
            if response.clicked() {
                action = Action::Apply;
            }
        }
        ui.set_clip_rect(ui.clip_rect().intersect(left_rect));
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        left(ui);
    });
    if let Some(status) = status {
        let left = (row.response.rect.left() + t.space_16 + t.space_4).min(actions_left);
        let right = (actions_left - t.space_8).max(left);
        let rect = egui::Rect::from_min_max(egui::pos2(left, inner.top()), egui::pos2(right, inner.bottom()));
        // Added after the actions, so status changes cannot change the button IDs.
        ui.put(rect, egui::Label::new(RichText::new(status).medium().color(t.form_dim)).truncate());
    }
    action
}

/// What every OK, Apply and Cancel button shares, wherever the row of them sits.
struct ActionLook {
    ok_enabled: bool,
    apply_enabled: bool,
    selected: Option<Action>,
    danger: bool,
}

impl ActionLook {
    fn new(ok_enabled: bool, apply_enabled: bool, selected: Option<Action>, danger: bool) -> Self {
        Self { ok_enabled, apply_enabled, selected, danger }
    }

    /// Cancel always works; OK needs valid inputs and an OK button; Apply needs valid inputs and
    /// something to apply (even on a placing card with no OK button, #35481).
    fn live(&self, kind: Action) -> bool {
        match kind {
            Action::Cancel => true,
            Action::Apply => self.apply_enabled,
            Action::Ok | Action::None => self.ok_enabled,
        }
    }

    /// OK carries the accent unless the keyboard marks another action.
    fn primary(&self, kind: Action) -> bool {
        kind == Action::Ok && self.selected.is_none_or(|s| s == Action::Ok)
    }
}

/// One OK, Apply or Cancel button, `padding` at its sides and at least `min_width` wide, with its
/// scenario handles (`dialog:ok`, `dialog:apply`, `dialog:cancel` and `dialog:<label>`).
fn action_button(ui: &mut Ui, label: &str, kind: Action, look: &ActionLook, padding: f32, min_width: f32, wrap: bool) -> Response {
    let t = Tokens::get();
    let ok_enabled = look.ok_enabled;
    let marked = look.selected == Some(kind);
    let primary = look.primary(kind);
    let live = look.live(kind);
    ui.spacing_mut().button_padding = vec2(padding, 0.0);
    let text = RichText::new(solidcraft_ui_text::tr_label(label)).size(t.font_label);
    let tone = if primary && ok_enabled {
        if look.danger { ButtonTone::Danger } else { ButtonTone::Primary }
    } else if marked {
        ButtonTone::Selected
    } else {
        ButtonTone::Normal
    };
    // Style after add_enabled sets the state, preserving the native button's ID and layout.
    let response = ui.add_enabled(live, |ui: &mut Ui| {
        let text = if primary && ok_enabled { text.bold_face() } else { text };
        let mut button = form_action_widget(ui, text, tone, marked && !primary, vec2(min_width, t.form_button_height));
        if wrap {
            button = button.wrap_mode(egui::TextWrapMode::Wrap);
        }
        ui.add(button)
    });
    t.button_bevel(ui, &response, false);
    pointer_on_hover(ui, &response);
    let key = match kind {
        Action::Ok => "dialog:ok",
        Action::Apply => "dialog:apply",
        _ => "dialog:cancel",
    };
    solidcraft_ui_registry::publish_target(key, response.rect);
    // OK keeps its script handle when a window with Apply calls it Done.
    let handle = if kind == Action::Ok && label == solidcraft_ui_text::tr("ui.dialog_done") { "OK" } else { label };
    solidcraft_ui_registry::publish_handle(&format!("dialog:{handle}"), response.rect.center());
    response
}

fn form_action_widget(ui: &Ui, text: RichText, tone: ButtonTone, selected: bool, min_size: egui::Vec2) -> egui::Button<'static> {
    styled_button(ui, text.into(), tone)
        .selected(selected)
        .wrap_mode(egui::TextWrapMode::Extend)
        .corner_radius(Tokens::get().control_radius)
        .min_size(min_size)
}

/// A full-width form action for entry cards, with the same control styling as dialog actions.
pub fn wide_form_button(ui: &mut Ui, label: &str, primary: bool, enabled: bool) -> Response {
    let t = Tokens::get();
    let size = vec2(dimension(ui.available_width()), t.form_button_height + t.space_8);
    let response = ui
        .allocate_ui_with_layout(size, egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
            ui.spacing_mut().button_padding = vec2(t.space_12, 0.0);
            ui.add_enabled(enabled, |ui: &mut Ui| {
                let text = RichText::new(label).size(t.font_button);
                let text = if primary && enabled { text.semibold() } else { text };
                let tone = if primary && enabled { ButtonTone::Primary } else { ButtonTone::Normal };
                ui.add(form_action_widget(ui, text, tone, false, size))
            })
        })
        .inner;
    t.button_bevel(ui, &response, false);
    pointer_on_hover(ui, &response);
    response
}

/// A panel's OK, Apply and Cancel in its header row (`DialogButtons::Top`): the footer's buttons,
/// in the footer's order, with its enabled states, keyboard and scenario handles. Each is as wide
/// as its label in the bold face, so the row keeps its place whatever the panel's inputs do.
/// Tokens: `form_button_height`, `font_label`, `space_4/8`, and the footer's button tokens.
pub struct HeaderActions<'a> {
    /// Right to left: OK, Apply, Cancel (those with a label).
    slots: Vec<(Action, &'a str, egui::Rect)>,
}

impl<'a> HeaderActions<'a> {
    /// Lays the buttons out right to left from `right`, centred on `band`, never past its left.
    pub fn new(ui: &Ui, band: egui::Rect, right: f32, ok: &'a str, apply: Option<&'a str>, cancel: &'a str) -> Self {
        let t = Tokens::get();
        let mut slots = Vec::new();
        let mut x = right;
        for (label, kind) in [(ok, Action::Ok), (apply.unwrap_or(""), Action::Apply), (cancel, Action::Cancel)] {
            if label.is_empty() {
                continue;
            }
            let text = ui.painter().layout_no_wrap(solidcraft_ui_text::tr_label(label).to_owned(), crate::type_face::bold(t.font_label), t.form_ink);
            let width = (text.size().x.ceil() + t.space_8 * 2.0).min((x - band.left()).max(0.0));
            let rect = egui::Rect::from_min_max(
                egui::pos2(x - width, band.center().y - t.form_button_height / 2.0),
                egui::pos2(x, band.center().y + t.form_button_height / 2.0),
            );
            slots.push((kind, label, rect));
            x = (rect.left() - t.space_4).max(band.left());
        }
        Self { slots }
    }

    /// Where the buttons start; `right` when there are none.
    pub fn left(&self, right: f32) -> f32 {
        self.slots.iter().map(|(_, _, rect)| rect.left()).fold(right, f32::min)
    }

    pub fn rect(&self, kind: Action) -> Option<egui::Rect> {
        self.slots.iter().find(|(k, _, _)| *k == kind).map(|(_, _, rect)| *rect)
    }

    /// Draws the buttons; returns what was clicked, or what Enter and Esc ask for.
    pub fn show(&self, ui: &mut Ui, ok_enabled: bool) -> Action {
        let valid = ok_enabled;
        let ok_enabled = valid && self.rect(Action::Ok).is_some();
        solidcraft_ui_registry::publish_count("dialog:ok:enabled", f64::from(ok_enabled && ui.is_enabled()));
        if self.rect(Action::Apply).is_some() {
            solidcraft_ui_registry::publish_count("dialog:apply:enabled", f64::from(valid && ui.is_enabled()));
        }
        let mut action = if ui.is_enabled() { keyboard(ui.ctx(), ok_enabled) } else { Action::None };
        let look = ActionLook::new(ok_enabled, valid, None, false);
        let padding = Tokens::get().space_8;
        for (kind, label, rect) in &self.slots {
            let builder = egui::UiBuilder::new()
                .id_salt(("header_action", *kind as u8))
                .max_rect(*rect)
                .layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight));
            let response = ui.scope_builder(builder, |ui| action_button(ui, label, *kind, &look, padding, 0.0, false)).inner;
            if response.clicked() {
                action = *kind;
            }
        }
        if let Some(all) = self.slots.iter().map(|(_, _, rect)| *rect).reduce(|a, b| a.union(b)) {
            solidcraft_ui_registry::publish_rect("dialog:header:actions", all);
        }
        action
    }
}

/// One equal-width secondary action, with optional existing icon master.
pub struct PairButton<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub icon: Option<&'a str>,
}

/// Equal-width secondary actions with optional icons and selected state. Tokens: `form_button_height, control_*, selected_bg, hover, font_label, text, icon/fill, accent, sketch_footer_icon_size, space_4/6/10`.
pub fn button_pair(ui: &mut egui::Ui, key: &str, states: [bool; 2], buttons: [PairButton<'_>; 2]) -> (bool, bool) {
    {
        let clicked = button_row_surface(ui, key, states, buttons, true);
        (clicked[0], clicked[1])
    }
}

/// Equal-width actions sharing the existing contained-card styling.
pub fn button_row_in_card<const N: usize>(ui: &mut Ui, key: &str, buttons: [PairButton<'_>; N]) -> [bool; N] {
    button_row_surface(ui, key, [false; N], buttons, false)
}

fn button_row_surface<const N: usize>(ui: &mut Ui, key: &str, states: [bool; N], buttons: [PairButton<'_>; N], rule: bool) -> [bool; N] {
    let t = Tokens::get();
    let ink = if rule { t.form_ink } else { t.text };
    if rule {
        t.secondary_hline(ui.painter(), ui.max_rect().x_range(), ui.cursor().top(), t.dialog_rule);
    }
    let mut clicked = [false; N];
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(t.space_10 as i8, t.space_6 as i8)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_6;
            let width = ((ui.available_width() - t.space_6 * N.saturating_sub(1) as f32) / N.max(1) as f32).max(0.0);
            for (index, button) in buttons.iter().enumerate() {
                let (rect, response) = ui.allocate_exact_size(vec2(width, t.form_button_height), egui::Sense::click());
                let on = states.get(index).copied().unwrap_or(false);
                ui.painter().rect(
                    rect,
                    t.control_radius,
                    if on {
                        t.selected_bg
                    } else if response.hovered() || response.has_focus() {
                        t.hover
                    } else {
                        if rule { t.control_fill } else { t.field }
                    },
                    t.control_border_stroke(if rule { t.control_border } else { t.border }),
                    egui::StrokeKind::Inside,
                );
                let label = solidcraft_ui_text::tr_label(button.label);
                let galley = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(t.font_label), ink);
                let icon_width = if button.icon.is_some() { t.sketch_footer_icon_size + t.space_4 } else { 0.0 };
                let left = rect.center().x - (galley.size().x + icon_width) / 2.0;
                let text_left = left + icon_width;
                let icon_x = if rule { left + t.sketch_footer_icon_size / 2.0 } else { (rect.left() + text_left) / 2.0 };
                let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
                if let Some(icon) = button.icon {
                    crate::icons::paint_icon(
                        &painter,
                        egui::Rect::from_center_size(egui::pos2(icon_x, rect.center().y), vec2(t.sketch_footer_icon_size, t.sketch_footer_icon_size)),
                        icon,
                        f32::from(t.icon.a()) / 255.0,
                    );
                }
                let ink = if on { crate::layout::ink_on(&t, t.selected_bg, ink, 4.5) } else { ink };
                painter.galley(egui::pos2(text_left, rect.center().y - galley.size().y / 2.0), galley, ink);
                response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, label));
                t.button_bevel(ui, &response, on);
                pointer_on_hover(ui, &response);
                solidcraft_ui_registry::publish_target(&format!("{key}:{}", button.key), rect);
                if let Some(value) = clicked.get_mut(index) {
                    *value = response.backing_on_hover_text(label).clicked();
                }
            }
        });
    });
    clicked
}

/// Shared button variants preserve native sizing and enabled-button translation.
#[derive(Clone, Copy, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    DangerOutlined,
    Normal,
    Primary,
    Small,
    Enabled(bool),
    Ghost,
    SmallSelected,
}

/// Selected palette shared by SmallSelected and opt-in persistent native buttons.
fn selected_button_palette(t: &Tokens) -> (egui::Color32, egui::Color32) {
    (t.selected_bg, t.selected_ink)
}

/// Persistent counterpart of SmallSelected at a caller's native rectangle. This opt-in recipe
/// leaves existing SmallSelected controls unchanged. Tokens: selected_bg/ink, form_primary,
/// accent, radius_sm, space_8. The underline is two logical pixels; focus uses native visuals.
pub fn persistent_button_shape(ui: &Ui, response: &Response, rect: egui::Rect) -> egui::Shape {
    let t = Tokens::get();
    let (fill, _) = selected_button_palette(&t);
    egui::Shape::Vec(vec![
        egui::Shape::rect_filled(rect, t.radius_sm, fill),
        egui::Shape::rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.0, t.form_primary), egui::StrokeKind::Inside),
        persistent_kept_shape(ui, response, rect),
    ])
}

/// [`persistent_button_shape`]'s accent underline alone, for an effect that is on while its tool is closed.
pub fn persistent_kept_shape(ui: &Ui, response: &Response, rect: egui::Rect) -> egui::Shape {
    let t = Tokens::get();
    let inset = t.space_8.min(rect.width() / 4.0);
    let y = rect.bottom() - t.space_4;
    let mut shapes =
        vec![egui::Shape::line_segment([egui::pos2(rect.left() + inset, y), egui::pos2(rect.right() - inset, y)], egui::Stroke::new(2.0, t.accent))];
    if response.has_focus() {
        shapes.push(native_button_focus(ui, response, rect));
    }
    egui::Shape::Vec(shapes)
}

/// The same standard focused-button outline used by native egui buttons, without resizing.
pub fn native_button_focus(ui: &Ui, response: &Response, rect: egui::Rect) -> egui::Shape {
    let visuals = ui.style().interact(response);
    egui::Shape::rect_stroke(rect, Tokens::get().radius_sm, visuals.bg_stroke, egui::StrokeKind::Inside)
}

/// The outline of a button that paints its own frame while it has the keyboard focus. On a button
/// filled with the accent (`filled`) it lies inside the edge, in the colour of the label.
/// Tokens: form_primary, on_accent, control_radius, space_2.
fn painted_button_focus(ui: &Ui, response: &Response, rect: egui::Rect, filled: bool) {
    if !(response.enabled() && response.has_focus()) {
        return;
    }
    let t = Tokens::get();
    let (rect, ink) = if filled { (rect.shrink(t.space_2), t.on_accent) } else { (rect, t.form_primary) };
    ui.painter().rect_stroke(rect, t.control_radius, egui::Stroke::new(1.5, ink), egui::StrokeKind::Inside);
}

fn button_widget(label: egui::WidgetText, options: Button) -> impl egui::Widget {
    move |ui: &mut Ui| {
        let widget = match options {
            Button::Small => styled_button(ui, label, ButtonTone::Normal).small(),
            Button::Primary => styled_button(ui, label, ButtonTone::Primary),
            Button::DangerOutlined => styled_button(ui, label, ButtonTone::DangerOutlined)
                .corner_radius(Tokens::get().control_radius)
                .min_size(vec2(0.0, Tokens::get().control_height)),
            Button::Ghost => styled_button(ui, label, ButtonTone::Ghost).frame(false),
            Button::SmallSelected => styled_button(ui, label, ButtonTone::Selected).small(),
            _ => styled_button(ui, label, ButtonTone::Normal),
        };
        ui.add(widget)
    }
}

/// A push button in one of the kit's variants. Runs `on_press` when pressed.
#[crate::plugin]
pub fn button(ui: &mut Ui, label: impl Into<egui::WidgetText>, options: Button) -> Response {
    let label = label.into();
    let key = label.text().to_owned();
    if super::settings_search::suppress_chrome(ui) && !super::settings_search::texts_hit(ui, &[&key]) {
        return super::settings_search::hidden_response(ui);
    }
    let response = match options {
        Button::Enabled(enabled) if super::settings_page_active(ui) => {
            ui.add_enabled(enabled, button_widget(solidcraft_ui_text::tr_label(&key).into(), options))
        }
        Button::Enabled(enabled) => ui.add_enabled_ui(enabled, |ui| ui.add(button_widget(solidcraft_ui_text::tr_label(&key).into(), options))).inner,
        _ => ui.add(button_widget(label, options)),
    };
    if !matches!(options, Button::Ghost) {
        Tokens::get().button_bevel(ui, &response, matches!(options, Button::SmallSelected));
    }
    pointer_on_hover(ui, &response);
    let key = if matches!(options, Button::Enabled(_)) { solidcraft_ui_text::tr_label(&key) } else { &key };
    publish_button(ui, &response, key);
    response
}

/// A named icon on the standard button, including its selected and disabled appearances.
pub(crate) fn named_icon_button(ui: &mut Ui, label: &str, icon: &str, style: Button) -> Response {
    let response = button(ui, super::fields::leading_icon_text(label), style);
    let tone = match style {
        Button::SmallSelected => ButtonTone::Selected,
        Button::Primary => ButtonTone::Primary,
        Button::DangerOutlined => ButtonTone::DangerOutlined,
        _ => ButtonTone::Normal,
    };
    let ink = button_appearance(ui, Some(&response), tone).ink;
    crate::icons::paint_ink(ui.painter(), super::fields::leading_icon_rect(ui, response.rect), icon, ink);
    response
}

/// The same button at an existing rectangle, with stable identity and centred native text.
/// Tokens: shared button colours; caller supplies its token-sized rectangle and optional typography.
pub fn button_at(ui: &mut Ui, id: &str, rect: egui::Rect, label: impl Into<egui::WidgetText>, options: Button) -> Response {
    let label = label.into();
    let key = label.text().to_owned();
    let response = ui
        .scope_builder(
            egui::UiBuilder::new().id_salt(id).max_rect(rect).layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)),
            |ui| {
                super::scope(ui, |ui| {
                    let draw = |ui: &mut Ui, label| ui.add_sized(rect.size(), button_widget(label, options));
                    match options {
                        Button::Enabled(enabled) => ui.add_enabled_ui(enabled, |ui| draw(ui, solidcraft_ui_text::tr_label(&key).into())).inner,
                        _ => draw(ui, label),
                    }
                })
            },
        )
        .inner;
    if !matches!(options, Button::Ghost) {
        Tokens::get().button_bevel(ui, &response, matches!(options, Button::SmallSelected));
    }
    pointer_on_hover(ui, &response);
    publish_button(ui, &response, &key);
    response
}

/// Accent action outside the footer, using the same shared button component.
pub fn primary_button(ui: &mut Ui, label: &str) -> Response {
    let response = button(ui, solidcraft_ui_text::tr_label(label), Button::Primary);
    solidcraft_ui_registry::publish_target(&format!("dialog:button:{label}"), response.rect);
    response
}

/// Accent action across its container inside `button_pair`'s inset, label centred. Tokens:
/// `form_primary, on_accent, form_button_height, font_label, control_radius, space_6/10`.
pub fn wide_primary_button(ui: &mut Ui, label: &str) -> Response {
    let t = Tokens::get();
    let text = RichText::new(solidcraft_ui_text::tr_label(label)).size(t.font_label);
    let response = egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(t.space_10 as i8, t.space_6 as i8))
        .show(ui, |ui| {
            let button = styled_button(ui, text.bold_face().into(), ButtonTone::Primary).corner_radius(t.control_radius);
            ui.add_sized(vec2(dimension(ui.available_width()), t.form_button_height), button)
        })
        .inner;
    t.button_bevel(ui, &response, false);
    pointer_on_hover(ui, &response);
    response
}

/// A secondary action that keeps its half of a paired footer when the primary action is gone.
/// The empty half keeps a second tap on the old primary action from hitting Cancel.
pub fn wide_secondary_with_empty_primary(ui: &mut Ui, secondary: &str) -> Response {
    wide_action_row(ui, secondary, |ui, size| {
        let _ = ui.allocate_space(size);
    })
    .0
}

/// A full-width row of a secondary action and the primary one, side by side in the order every
/// dialog footer uses (Cancel left of OK), each half the row: `(secondary, primary)`.
pub fn wide_secondary_and_primary(ui: &mut Ui, secondary: &str, primary: &str) -> (Response, Response) {
    wide_action_row(ui, secondary, |ui, size| wide_pair_button(ui, size, primary, ButtonTone::Primary))
}

fn wide_action_row<R>(ui: &mut Ui, secondary: &str, primary: impl FnOnce(&mut Ui, egui::Vec2) -> R) -> (Response, R) {
    let t = Tokens::get();
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(t.space_10 as i8, t.space_6 as i8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = t.space_6;
                let size = vec2(dimension((ui.available_width() - t.space_6) / 2.0), t.form_button_height);
                let secondary = wide_pair_button(ui, size, secondary, ButtonTone::Normal);
                (secondary, primary(ui, size))
            })
            .inner
        })
        .inner
}

fn wide_pair_button(ui: &mut Ui, size: egui::Vec2, label: &str, tone: ButtonTone) -> Response {
    let t = Tokens::get();
    let mut text = RichText::new(solidcraft_ui_text::tr_label(label)).size(t.font_label);
    if matches!(tone, ButtonTone::Primary) {
        text = text.bold_face();
    }
    let response = ui.add_sized(size, styled_button(ui, text.into(), tone).corner_radius(t.control_radius));
    t.button_bevel(ui, &response, false);
    pointer_on_hover(ui, &response);
    response
}

#[cfg(test)]
#[path = "actions_tests.rs"]
mod tests;

// Additional identities must never replace an existing field handle in compound rows.
fn publish_button(ui: &Ui, response: &Response, label: &str) {
    let key = format!("dialog:button:{}:{label}", super::layout::label(ui));
    solidcraft_ui_registry::publish_target(&key, response.rect);
}

/// Nested action menu in a dense table. Tokens: scope control/font tokens.
pub fn action_menu(ui: &mut Ui, label: &str, items: &[super::Item]) -> Option<super::Item> {
    let button = super::text_button(ui, solidcraft_ui_text::tr_label(label), true);
    solidcraft_ui_registry::publish_target(&format!("dialog:menu:{label}"), button.rect);
    super::Menu::button_items(&button, items)
}

/// Borderless compact table actions. Existing star glyphs keep their identities; arrows
/// use the kit chevron rather than a font-dependent triangle. Tokens: form_close_size,
/// space_4, control_radius, form_primary/dim/ink, selected_bg, hover, font_label; form_primary
/// outlines the button with the keyboard focus.
pub fn compact_button(ui: &mut Ui, glyph: &str, tooltip: &str, enabled: bool, selected: bool) -> Response {
    compact_button_presentation(ui, glyph, tooltip, enabled, selected, false)
}

/// An ink-only toggle: the selected glyph carries the accent, with a quiet hover surface.
/// Tokens: compact_button tokens, text (neutral hover), form_primary (focus).
pub fn compact_toggle(ui: &mut Ui, glyph: &str, tooltip: &str, enabled: bool, selected: bool) -> Response {
    compact_button_presentation(ui, glyph, tooltip, enabled, selected, true)
}

fn compact_button_presentation(ui: &mut Ui, glyph: &str, tooltip: &str, enabled: bool, selected: bool, toggle: bool) -> Response {
    let t = Tokens::get();
    let arrow = matches!(glyph, MOVE_UP | MOVE_DOWN);
    let width = if arrow { t.form_close_size - t.space_4 } else { t.form_close_size };
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            let (rect, response) = ui.allocate_exact_size(vec2(width, t.form_close_size), egui::Sense::click());
            if response.hovered() || (selected && !toggle) {
                let fill = if toggle {
                    t.text.gamma_multiply(0.06)
                } else if selected {
                    t.selected_bg
                } else {
                    t.hover
                };
                ui.painter().rect_filled(rect, t.control_radius, fill);
            }
            painted_button_focus(ui, &response, rect, false);
            let ink = if !ui.is_enabled() {
                t.form_dim.gamma_multiply(0.35)
            } else if selected {
                t.form_primary
            } else {
                t.form_dim
            };
            if arrow {
                let icon = rect.shrink(t.form_icon_inset);
                if glyph == MOVE_UP {
                    crate::icons::paint_ink_flipped(ui.painter(), icon, "chevron", ink);
                } else {
                    crate::icons::paint_ink(ui.painter(), icon, "chevron", ink);
                }
            } else {
                let font = egui::FontId::proportional(t.font_label);
                let galley = ui.painter().layout_no_wrap(glyph.into(), font.clone(), ink);
                let bounds = galley.mesh_bounds;
                if bounds.is_positive() && bounds.is_finite() {
                    // CENTER_CENTER aligns the font's metrics box, but no bundled face draws the
                    // star: a system fallback draws it, and its ink rides high inside that box
                    // (#26755). Centre the ink itself on the button; the horizontal placement
                    // stays as it was.
                    let pos = egui::pos2(rect.center().x - galley.rect.width() / 2.0, rect.center().y - bounds.center().y);
                    ui.painter().galley(pos, galley, ink);
                } else {
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, glyph, font, ink);
                }
            }
            response.widget_info(|| {
                if toggle {
                    egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), selected, solidcraft_ui_text::tr_label(tooltip))
                } else {
                    egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), glyph)
                }
            });
            response
        })
        .inner;
    publish_button(ui, &response, glyph);
    pointer_on_hover(ui, &response);
    response.backing_on_hover_text(solidcraft_ui_text::tr_label(tooltip))
}

/// Secondary action with an existing icon, optionally using the danger ink. Keeps button handles.
/// In a truncating layout (such as a footer's left slot), fits the available width.
pub fn icon_label_button(ui: &mut Ui, label: &str, icon: &str, enabled: bool, danger: bool) -> Response {
    icon_label_presentation(ui, solidcraft_ui_text::tr_label(label), Some(icon), enabled, false, danger, false)
}

/// Icon-only action with an accessible name and tooltip, using the shared action
/// geometry, enabled state and optional danger ink. Tokens: icon-label action tokens.
pub fn icon_action(ui: &mut Ui, label: &str, icon: &str, enabled: bool, danger: bool) -> Response {
    let response = icon_label_button(ui, "", icon, enabled, danger).backing_on_hover_text(label);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled && ui.is_enabled(), label));
    response
}

/// Compact stage actions share the icon-label button's frame, typography and hit target.
pub fn icon_label_width(ui: &Ui, label: &str, icon: Option<&str>, primary: bool) -> f32 {
    let t = Tokens::get();
    let font = if primary { crate::type_face::semibold(t.font_button) } else { egui::FontId::proportional(t.font_label) };
    ui.painter().layout_no_wrap(label.into(), font, t.form_ink).size().x.ceil()
        + 2.0
            * if primary {
                t.space_16
            } else if icon.is_some() {
                t.space_10
            } else {
                t.space_12
            }
        + if icon.is_some() { t.space_14 + t.space_6 } else { 0.0 }
}

pub fn icon_label_action(ui: &mut Ui, label: &str, icon: Option<&str>, enabled: bool, primary: bool) -> Response {
    icon_label_presentation(ui, label, icon, enabled, primary, false, false)
}

pub fn compact_icon_label_button(ui: &mut Ui, label: &str, icon: &str, enabled: bool) -> Response {
    icon_label_presentation(ui, label, Some(icon), enabled, false, false, true)
}

/// A name chip and quiet actions in a selection card. Feature code supplies command data only.
pub fn selection_actions(ui: &mut Ui, name: &str, actions: &[super::StageAction<'_>]) -> Option<usize> {
    let t = Tokens::get();
    let accent = solidcraft_theme::TabAccent::current(ui.ctx());
    ui.spacing_mut().interact_size.y = t.control_height - t.space_2;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = t.space_2;
        let font = crate::type_face::semibold(t.font_small);
        let width = ui.painter().layout_no_wrap(name.into(), font.clone(), accent.ink).size().x.min(t.form_label_width) + t.space_12;
        let (rect, name_response) = ui.allocate_exact_size(vec2(width, t.control_height - t.space_2), egui::Sense::click());
        name_response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
        super::text::paint_text(ui, rect.shrink2(vec2(t.space_6, 0.0)), name, font, accent.ink, false);
        solidcraft_ui_registry::publish_target("selection:name", rect);
        let mut clicked = name_response.clicked().then_some(actions.len());
        for (index, action) in actions.iter().enumerate() {
            let response = ui
                .add_enabled_ui(action.enabled, |ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(t.control_height - t.space_2, t.control_height - t.space_2), egui::Sense::hover());
                    icon_button_colored(ui, rect, action.icon.unwrap_or("inspect"), action.label, action.primary.then_some(accent.ink))
                })
                .inner;
            solidcraft_ui_registry::publish_target(&format!("selection:action:{index}"), response.rect);
            if response.clicked() {
                clicked = Some(index);
            }
            if let Some(reason) = action.reason {
                response.backing_on_disabled_hover_text(reason);
            }
        }
        clicked
    })
    .inner
}

fn icon_label_presentation(ui: &mut Ui, label: &str, icon: Option<&str>, enabled: bool, primary: bool, danger: bool, dense: bool) -> Response {
    let t = Tokens::get();
    let width = icon_label_width(ui, label, icon, primary);
    let width = if ui.style().wrap_mode == Some(egui::TextWrapMode::Truncate) { width.min(dimension(ui.available_width())) } else { width };
    let paint = |ui: &mut Ui| {
        let (rect, response) =
            ui.allocate_exact_size(vec2(width, if dense { t.control_height - t.space_2 } else { t.control_height }), egui::Sense::click());
        let ink = if danger {
            t.form_error
        } else if primary {
            t.on_accent
        } else {
            t.form_ink
        };
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        painter.rect(
            rect,
            t.control_radius,
            if primary {
                t.form_primary
            } else if response.hovered() {
                t.hover
            } else {
                t.control_fill
            },
            if primary { egui::Stroke::NONE } else { t.control_border_stroke(t.control_border) },
            egui::StrokeKind::Inside,
        );
        painted_button_focus(ui, &response, rect, primary);
        let mut left = rect.left()
            + if primary {
                t.space_16
            } else if icon.is_some() {
                t.space_10
            } else {
                t.space_12
            };
        if let Some(icon) = icon {
            crate::icons::paint_ink(
                &painter,
                egui::Rect::from_center_size(egui::pos2(left + t.space_14 / 2.0, rect.center().y), vec2(t.space_14, t.space_14)),
                icon,
                ink,
            );
            left += t.space_14 + t.space_6;
        }
        super::text::paint_text(
            ui,
            egui::Rect::from_min_max(egui::pos2(left, rect.top()), rect.max),
            label,
            if primary { crate::type_face::semibold(t.font_button) } else { egui::FontId::proportional(t.font_label) },
            ink,
            false,
        );
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
        pointer_on_hover(ui, &response);
        response
    };
    // A scope cannot reserve its natural width in the parent's wrapping row.
    let response = if super::settings_page_active(ui) { ui.add_enabled(enabled, paint) } else { ui.add_enabled_ui(enabled, paint).inner };
    let key = format!("dialog:button:{}:{label}", super::layout::label(ui));
    solidcraft_ui_registry::publish_handle(&key, response.rect.center());
    solidcraft_ui_registry::publish_rect(&key, response.rect);
    response
}

/// Ribbon overflow action on the shared menu row, retaining shortcut, accessibility and enabled state.
/// Tokens: MenuItem's typography, spacing and semantic icon palette.
pub fn command_menu_button(ui: &mut Ui, id: &str, label: &str, icon: &str, shortcut: &str, enabled: bool) -> Response {
    let mut item = super::MenuItem::new(id, label, icon);
    item.shortcut = shortcut;
    item.enabled = enabled;
    item.show(ui)
}
